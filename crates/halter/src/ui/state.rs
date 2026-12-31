//! What the terminal UI shows, built from the session's events and the keys pressed. It holds
//! no terminal code, so tests drive it with events and keys alone.

mod arriving_files;
mod background_jobs;
mod chosen_row;
mod helpers;
mod inspecting;
mod naming_files;
mod pages;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::ops::{ControlFlow, Range};
use std::path::{Path, PathBuf};
use std::time::Duration;

use halter_core::active_path::active_path;
use halter_core::advisor::ASK_ADVISOR;
use halter_core::approval::{Decision, Question, ScriptFile};
use halter_core::approval::{NoAnswerReason, ReviewAnswer};
use halter_core::attached_files::{
    attached_list, names_by_number, own_words, without_called_skill, words_to_send_again,
};
use halter_core::boundary::Boundary;
use halter_core::brew::BREW_INSTALL;
use halter_core::changed_profile::{ChangedProfile, profile_now};
use halter_core::check_command::as_run;
use halter_core::check_said::CheckSaid;
use halter_core::checkpoint_store::snapshot::SnapshotProgress;
use halter_core::checkpoint_store::store_summary::StoreSummary;
use halter_core::checkpoints::CheckpointFailure;
use halter_core::command_label::command_label;
use halter_core::command_result::{CommandResult, CommandVerdict};
use halter_core::compacted_view::read_in_place;
use halter_core::compaction::due_when_asked;
use halter_core::copy_out::COPY_OUT;
use halter_core::event::{
    CalledServer, CheckSetting, EndReason, Entry, Guard, Line, SessionChange, SwitchedHook,
    SwitchedSkill, ToolStatus, Totals,
};
use halter_core::explorer::EXPLORE;
use halter_core::extensions::{OfferedSkill, SetHook};
use halter_core::helper_run::HelperRole;
use halter_core::hook::failure_after_a_call;
use halter_core::inspection::left_changed;
use halter_core::job_ending::JobEnding;
use halter_core::job_input::{self, ports_of_a_start};
use halter_core::live_copy::CopyState;
use halter_core::manifest::Manifest;
use halter_core::message_file::MessageFile;
use halter_core::meter::{CacheUse, MeterRow, cache_in_use, meter_now, meter_rows};
use halter_core::model::{Block, ModelFailure, ModelProgress};
use halter_core::notes::{Note, NoteAnswer, NoteText, PROPOSE_NOTE};
use halter_core::open_folders::recorded_open_folders;
use halter_core::page_comments::PageComments;
use halter_core::pasted_text::PastedPart;
use halter_core::picked_file::PickedFile;
use halter_core::picture::SavedPicture;
use halter_core::policy::{Policy, PolicyChange};
use halter_core::profile::{ModelSettings, Profile};
use halter_core::project_instructions::ProjectInstructions;
use halter_core::push::push_tool::PUSH;
use halter_core::receipt::{Receipt, RewindKind};
use halter_core::report::session_report;
use halter_core::retry::MAX_ATTEMPTS;
use halter_core::reviewer::reviewer_retired;
use halter_core::rewind::checkbox_file::CheckboxFile;
use halter_core::rewind::differences::FileDifferences;
use halter_core::rewind::part_changes::PartChanges;
use halter_core::rewind::{RewindRefused, RewindTo, untouched_text};
use halter_core::rewind_targets::rewind_targets;
use halter_core::run_outside::RUN_OUTSIDE;
use halter_core::session::{
    Event, recorded_allowed_hosts, recorded_hook_switch, recorded_servers_off, recorded_tool_words,
};
use halter_core::session_skills::SessionSkill;
use halter_core::show_tool::{self, SHOW};
use halter_core::shown_page::{PageKind, ShownPage};
use halter_core::skills::FoundSkill;
use halter_core::tool::edit::named_file;
use halter_core::tool_findings::has_outside_text;
use halter_core::tool_word::ToolWord;
use halter_core::totals::session_totals;
use halter_core::user_check::check_now;
use halter_core::view_tool::{VIEW, asked_for, shown_to_a_person};
use halter_core::web_tools::{WHAT_IS_SENT, WebTool, calls_to, is_first_web_call, search_choice};
use halter_core::when_asked::WhenAsked;
use halter_models::KnownProvider;
use jiff::{SignedDuration, Timestamp};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui_textarea::{CursorMove, DataCursor, TextArea};
use serde_json::Value;

use self::arriving_files::Arriving;
pub(crate) use self::arriving_files::Taken;
use self::background_jobs::{BesideJobs, OpeningAgain, result_of_a_job};
pub(crate) use self::naming_files::SentFile;
use self::naming_files::{Listed, is_the_same_message, sent_files};
use crate::additions::Addition;
use crate::held_prompts::HeldPrompts;
use crate::hub_work::{Came, DownloadAsk, HubAnswer, HubAsk, HubWork, Loading};
use crate::key_test::{KeyTest, KeyToAdd, owner_of};
use crate::model_choices::{ModelChoices, Picked, PickedFor, is_one_model, server_name};
use crate::pasted_key::PastedKey;
use crate::project_notes::ListedNote;
use crate::report_text::{report_text, short_form};
use crate::rewind::cannot_be_undone;
use crate::server_config::ServerConfig;
use crate::server_review::ReadServer;
use crate::server_setup::NewServer;
use crate::skill_commands::SkillCommand;
use crate::stored_keys::{is_key_of, variable_with_key};
use crate::ui::background::Shade;
use crate::ui::cache_time::CacheTime;
use crate::ui::changes_page::ChangesPage;
use crate::ui::clipboard::Copied;
use crate::ui::closing_page::{ClosesFor, ClosingPage};
use crate::ui::cut_off_bar::{CutOffPrompt, Doing};
use crate::ui::edit_diff::{EditDiff, EditHashes, early_diff, edit_diff};
use crate::ui::gate_question::{Asking, GateQuestion, SETTLE_AFTER_THE_SAME_KEY, settled};
use crate::ui::glyphs::Glyphs;
use crate::ui::helpers_page::HelpersPage;
use crate::ui::inspection_page::InspectionPage;
use crate::ui::item_lines::{ItemLook, plain, token_count};
use crate::ui::items::{Items, RowsInSight};
use crate::ui::job_words::job_words;
use crate::ui::jobs_page::JobsPage;
use crate::ui::layout::{Detail, Heading, View};
use crate::ui::listed_helpers::running_helpers;
use crate::ui::listed_jobs::running_jobs;
use crate::ui::long_pastes::LongPastes;
use crate::ui::model_facts::ModelFacts;
use crate::ui::model_page::switch::{self, SwitchPage};
use crate::ui::model_page::{self, ModelPage, Named};
use crate::ui::model_wait::ModelWait;
use crate::ui::named_files::NamedFiles;
use crate::ui::notes_page::{self, NotesPage};
use crate::ui::outside_source::outside_source;
use crate::ui::pages_page::{PagesAsk, PagesPage};
use crate::ui::report_page::{self, ReportPage};
use crate::ui::rewind_menu::RewindMenu;
use crate::ui::rewind_page::{Asked, RewindPage};
use crate::ui::rewind_receipt;
use crate::ui::run_parts::{FilesOfPart, FilesOfStep, ListOfPrompt, RunParts};
use crate::ui::selection::{ScreenText, Selection, Spot};
use crate::ui::settings::{Bell, OpenPages, Setting, Settings, StepTitles};
use crate::ui::settings_page::{
    self, Appearance, ApprovedServer, InForce, PolicyFile, Reviewed, SettingsPage, ToReview,
};
use crate::ui::slash_command::{self, Choice, SlashCommand, Then};
use crate::ui::step_files::StepFiles;
use crate::ui::theme::marks;
use crate::ui::theme::{ColourSupport, Theme, ThemeName};
use crate::ui::to_open::ToOpen;

/// The rows a page key scrolls a page shown in place of the conversation by.
const PAGE_ROWS: usize = 10;

/// The most of a running command's output kept for the screen, which shows only its newest
/// lines.
const LIVE_BYTES: usize = 4096;

/// One thing on the screen's conversation, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Item {
    /// The user's prompt, the top of a new rope.
    Prompt {
        /// What the user wrote.
        text: String,
        /// The files that came with it.
        files: Vec<SentFile>,
    },
    /// Halter's reply, as it streams and once it is whole.
    Reply {
        /// The reply's text so far.
        text: String,
    },
    /// A shell command, running or ended, or a call to any other tool than the edit.
    Command {
        /// The mark in front of it, which tells the two apart.
        mark: &'static str,
        /// The id of the tool call, which its end is matched by.
        call_id: String,
        /// The `seq` of its started line, which its live output is matched by.
        seq: u64,
        /// The command as the model wrote it. For another tool its name and its input.
        command: String,
        /// The same as short as a person still knows it by.
        label: String,
        /// When it started, for the counter while it runs.
        started: Timestamp,
        /// The newest output while it runs, up to a few kilobytes.
        live: String,
        /// How it ended, or none while it runs.
        end: Option<StepEnd>,
    },
    /// A file edit, running or ended.
    Edit {
        /// The id of the tool call, which its end is matched by.
        call_id: String,
        /// The file as the model named it.
        path: String,
        /// The lines it changed, once it has ended well.
        diff: Option<EditDiff>,
        /// How it ended, or none while it runs.
        end: Option<StepEnd>,
    },
    /// A tool call that never ran: the model named no known tool or gave input that does not
    /// fit, or the prompt ended before the call's turn came. An edit refused before it started
    /// is an `Edit` with its failure instead.
    NotRun {
        /// The tool the model named.
        name: String,
        /// The input as the model wrote it, on one line.
        input: String,
        /// Why it didn't run.
        reason: String,
        /// How the record says it ended.
        status: ToolStatus,
    },
    /// Something Halter itself has to say, such as a failed model call.
    Notice {
        /// What it says.
        text: String,
    },
    /// A rewind, where the conversation goes on after it.
    Rewound {
        /// Where it went back to, as a user would say it.
        place: String,
        /// What it took back.
        kind: RewindKind,
        /// What it did and what it could not do.
        receipt: Box<Receipt>,
    },
    /// A message the user added while the prompt ran, placed where Halter read it.
    Message {
        /// What the user wrote.
        text: String,
        /// The files that came with it.
        files: Vec<SentFile>,
    },
    /// The end of a prompt.
    End {
        /// Why it ended.
        end: EndReason,
        /// What the prompt used.
        totals: Totals,
        /// How long the prompt ran, from its first line to its last.
        seconds: u64,
    },
}

impl Item {
    /// Whether it is a step that has not ended.
    pub(crate) fn runs(&self) -> bool {
        matches!(
            self,
            Item::Command { end: None, .. } | Item::Edit { end: None, .. }
        )
    }
}

/// How long the conversation was and how many rows showed it, at the last draw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ConversationView {
    /// The conversation's lines.
    pub(crate) lines: usize,
    /// The rows it had.
    pub(crate) rows: usize,
}

/// Rows one turn of the mouse wheel scrolls.
const WHEEL_ROWS: usize = 3;

/// What a rewind that changed files says when no snapshot could be taken after it.
const NO_UNDO: &str = "No checkpoint could be taken after the rewind, so what it did to the files \
                       can't be undone.";

/// The session that is to take this one's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplacedBy {
    /// A new one.
    NewSession,
    /// An earlier one of the project.
    EarlierSession,
    /// This one, opened again with what the user turned on.
    ThisOneWithMore,
    /// This one, opened again to read its model's key.
    ThisOneWithItsKey,
    /// This one, once its model has written notes for the model the user picked.
    ThisOneOnceNotesAreWritten,
    /// This one, opened again with the model the user picked.
    ThisOneWithAnotherModel,
}

impl ReplacedBy {
    /// What a key gets that must wait until it is done.
    fn under_way(self) -> &'static str {
        match self {
            ReplacedBy::NewSession => "Halter is starting a new session.",
            ReplacedBy::EarlierSession => "Halter is opening that session.",
            ReplacedBy::ThisOneWithMore => "Halter is giving this session what you turned on.",
            ReplacedBy::ThisOneWithItsKey => "Halter is opening this session again.",
            ReplacedBy::ThisOneOnceNotesAreWritten => {
                "This model is writing notes for the next one. Press esc to stay with it."
            }
            ReplacedBy::ThisOneWithAnotherModel => "Halter is changing the model.",
        }
    }
}

/// A prompt that ran for longer rings the bell when it ends, since the user may have stopped
/// watching it.
const LONG_PROMPT_SECONDS: u64 = 60;

/// A prompt that ran for longer has the short form of the report below it, since the user may have left
/// it to work.
const REPORTED_PROMPT_SECONDS: u64 = 10 * 60;

/// How soon a second press at the same spot must follow the first to pick a word, and a
/// third the row.
const QUICK_TURN: SignedDuration = SignedDuration::from_millis(500);

/// A message sent while Halter works, shown above the writing area until Halter reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Waiting {
    /// What the user wrote.
    pub(crate) text: String,
    /// The files that came with it, once it is recorded.
    files: Vec<SentFile>,
    /// Whether the session has written it to the record, so the next model call reads it.
    recorded: bool,
}

/// How a step ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StepEnd {
    /// How the tool call ended.
    pub(crate) status: ToolStatus,
    /// The command's exit code, when it ran to its end.
    pub(crate) exit_code: Option<i32>,
    /// How long it ran, when that is known.
    pub(crate) duration_ms: Option<u64>,
    /// What the model was shown.
    pub(crate) output: String,
    /// How many bytes of the output are left out of that.
    pub(crate) bytes_left_out: u64,
    /// How the command went, when it ran to its end. For a call about a background job it is the
    /// job's command, once that ended.
    pub(crate) result: Option<CommandResult>,
    /// Whether it went well: a command by its result, any other tool by its word.
    pub(crate) passed: bool,
    /// The picture that the model was shown, if it was shown one.
    pub(crate) picture: Option<SavedPicture>,
    /// The page that the user was shown, if they were shown one.
    pub(crate) page: Option<ShownPage>,
    /// Where the first text from outside came from that the session had read by then, when that page
    /// is an app.
    pub(crate) outside_source: Option<String>,
}

/// What a key press asks the session to do.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    /// Start a prompt with this text.
    Send(String),
    /// Start a prompt with this text, or add it to the running one, with these files and with these
    /// long pastes in it.
    SendWithFiles(String, Vec<PickedFile>, Vec<PastedPart>),
    /// Read the file that is typed like this after an `@`.
    ReadFile(String),
    /// Find the files in this folder, as it is typed, or in the project when there is none.
    ListFiles(Option<String>),
    /// Say whether files are at all the paths that one of these ways to read a paste gives.
    FindDropped {
        /// The number that the answer brings back.
        arrival: u64,
        /// The paths of each way.
        readings: Vec<Vec<PathBuf>>,
    },
    /// Take the picture on the clipboard, under a name that is not one of these.
    TakePicture {
        /// The number that the answer brings back.
        arrival: u64,
        /// The names that are taken.
        taken: BTreeSet<String>,
    },
    /// Open this outside the terminal.
    Open(ToOpen),
    /// Read which files a part of the work changed.
    ReadPart(FilesOfPart),
    /// Read which files the command of a step changed.
    ReadStep(FilesOfStep),
    /// Read what became of the checkboxes in a file that a prompt names.
    ReadList(ListOfPrompt),
    /// Carry on a prompt that was cut off.
    CarryOn,
    /// Stop the running prompt, or end one that was cut off.
    Cancel,
    /// End the session and leave.
    Quit,
    /// Answer the gate's question about this call.
    Decide {
        /// The call the question is about.
        call_id: String,
        /// Run it once, or don't run it.
        decision: Decision,
    },
    /// Let commands write in this folder for the session, and make the copy of this call.
    CopyAndOpen {
        /// The call the question is about.
        call_id: String,
        /// The folder, as the question gave it.
        folder: String,
    },
    /// Say what this rewind would do.
    PreviewRewind(RewindTo),
    /// Read what this rewind would change in each file.
    ReadDifferences(RewindTo),
    /// Say what the session has changed in the project.
    ReadChanges,
    /// Write to the record what the user changed.
    Change(SessionChange),
    /// Do this rewind.
    Rewind(RewindTo),
    /// Stop the background job with this number.
    StopJob(u32),
    /// Have the session's inspector try the work.
    Inspect,
    /// Compact the older turns before the next turn, and have the model keep this in its notes.
    Compact(Option<String>),
    /// Start a new session, and close this one once that has started.
    NewSession,
    /// Open the earlier session with this id, and close this one once that is open.
    OpenSession(String),
    /// Close this session and open it again with these, which it runs without so far.
    GiveMore(BTreeSet<Addition>),
    /// Close this session and open it again, so that it reads its model's key.
    UseNewKey,
    /// Close this session and open it again with the model of this profile.
    ChangeModel(Box<Picked>),
    /// Have the titles of the parts of the work written this way from now on.
    TitleParts(StepTitles),
    /// Have the model write notes for the change to this profile, which is about to come.
    WriteNotesFor(Box<ChangedProfile>),
}

/// What a key asks of the screen itself, which the session has no part in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ScreenAction {
    /// Show the whole conversation in the user's pager.
    Pager,
    /// Show the bytes of these script files, as the gate's question showed them, in the
    /// user's pager.
    ReadScripts(Vec<ScriptFile>),
    /// Show a text that the conversation doesn't hold, in the user's pager: what the model reads in
    /// place of the older turns, or one of the report's.
    ReadText(String),
    /// Show what a rewind would change in each file, in the user's pager.
    Differences {
        /// Where the rewind goes back to, as in `before prompt 2`.
        place: String,
        /// The files.
        differences: Box<FileDifferences>,
    },
    /// Show the conversation of the helper with this number, in the user's pager.
    ReadHelper(u32),
    /// Put this text on the system clipboard.
    Copy(String),
    /// Put the command that prints the session's meter on the system clipboard.
    CopyMeterCommand,
    /// Draw every cell again, as after a command wrote over the screen.
    Redraw,
    /// Open this text in the user's editor, and give it back with `take_edited`.
    Editor(String),
    /// Keep this setting for the next session.
    Remember(Setting),
    /// Read or change the user's notes about the project.
    Notes(NotesAsk),
    /// Show the project's pages, or do something with one.
    Pages(PagesAsk),
    /// Find the models that the session can change to, or change where the choice is saved.
    Models(ModelsAsk),
    /// Read or change the user's policy file.
    Settings(SettingsAsk),
    /// Keep this answer to a question in the user's policy file. It holds in the open session
    /// already.
    KeepAnswer(PolicyChange),
    /// Switch the session between the modes ask and allow.
    SwitchMode,
    /// Show the project's earlier sessions, and open the one the user picks with
    /// `open_session`.
    Sessions,
    /// Ring the terminal's bell, so a window out of sight shows that Halter is done.
    Bell,
}

/// What a key asks of the models that Halter can work with.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ModelsAsk {
    /// Find those that the session can change to, and give them to `show_models` with this, what
    /// the user typed of a name.
    Show(Option<String>),
    /// Find those that can advise, and give the page to `show_models_for_the_advisor`.
    ShowForTheAdvisor,
    /// Make the model that the session uses the one new sessions start with.
    Keep,
    /// Open the profile file in the user's editor.
    Edit,
    /// Test this key with its provider, and store it when it works.
    TestKey(KeyToAdd, PastedKey),
    /// Open the named add form and return to the picker when it closes.
    AddAccount(&'static str),
    /// Ask this of Hugging Face, and give the page its answer.
    Hub(HubAsk),
    /// Begin or end a download.
    Download(DownloadAsk),
    /// Look again where the session's model runs, since the user wants to send it something that
    /// `held` keeps back, and give the answer to `looked_again`.
    LookAgain,
}

/// What a key asks of the user's notes about the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotesAsk {
    /// Show them, with `show_notes`.
    Show,
    /// Keep this one, which the user typed.
    Remember(NoteText),
    /// Write what the user said about this one.
    Answer(Note, NoteAnswer),
    /// Open this one in the user's editor, and keep what it left.
    Edit(Note),
}

/// What a key asks of the user's policy file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SettingsAsk {
    /// Open the API key manager from the model page.
    NamedKeys,
    /// Show it, with `show_settings`.
    Show,
    /// Change this setting, which the page showed as this policy has it.
    Change(Box<Policy>, PolicyChange),
    /// Take back this host, which the user allowed for the session.
    TakeBack(String),
    /// Switch this MCP server on or off in the open session, and leave the file as it is.
    SwitchServer(String, bool),
    /// Switch the hook with settings of this SHA-256 on or off in the open session, and leave the
    /// file as it is.
    SwitchHook(String, bool),
    /// Switch the skill of this name on or off in the open session, and leave the policy file.
    SwitchSkill(String, bool),
    /// Show what this skill says to the model in the user's pager.
    ShowSkill(FoundSkill),
    /// Show all of this in the pager, and then ask whether the user approves it.
    Review(ToReview),
    /// Keep the user's yes to this and turn it on.
    Approve(Reviewed),
    /// Read the MCP server of this name and show it as the first step of its review.
    ReadServer(String),
    /// Start this server, with its credentials or without, and show the tools it has.
    StartServer(Box<ReadServer>, bool),
    /// Look for the MCP server of this config.
    FindServer(Box<ServerConfig>),
    /// Add this MCP server to the file and store its keys, those of the given names also in the
    /// place of other ones, and show the first step of its review.
    AddServer(Box<NewServer>, BTreeSet<String>),
    /// Take this step in the setup of GitHub.
    GitHub(settings_page::GitHubAsk),
    /// Keep the user's yes to this server and turn it on.
    ApproveServer(Box<ApprovedServer>),
    /// Show this in the pager, which is all of what the page shows a part of.
    ShowInFull(String),
    /// Show the script of a hook with this command in the user's pager.
    ShowScript(Vec<String>),
    /// Give the tool that the model calls by this name another word in the open session, and leave
    /// the file as it is.
    SetToolHere(String, ToolWord),
    /// Turn the web search on or off in the open session, and leave the file as it is.
    SwitchSearch(bool),
    /// Make this change in the open session alone, since the policy file has it that way already.
    SwitchHere(PolicyChange),
    /// Make this model the advisor's and turn the advisor on.
    NameAdvisor(Box<Picked>),
    /// Open the user's file in their editor, at this line where one is wrong.
    OpenFile(Option<usize>),
    /// A request to the account manager.
    ApiKey(settings_page::api_keys::Ask),
}

/// A screen row that a click copies text from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CopyRow {
    /// The row on the screen.
    pub(crate) row: u16,
    /// The column of the copy icon on that row, which a click must land on or beside, or none
    /// when a click anywhere on the row copies.
    pub(crate) column: Option<u16>,
    /// The text the click copies.
    pub(crate) text: String,
    /// What the text is, as the note after the copy names it.
    pub(crate) what: &'static str,
}

/// A screen row that shows a picture or its step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PictureRow {
    /// The row on the screen.
    pub(crate) row: u16,
    /// The picture that a click on it opens.
    pub(crate) picture: SavedPicture,
}

/// A row on the screen that a click opens or closes, as a title and a step have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeadingRow {
    /// The row in the terminal window.
    pub(crate) row: u16,
    /// The column of its arrow.
    pub(crate) column: u16,
    /// What it opens.
    pub(crate) opens: Heading,
}

/// Whether the terminal's window has the user's attention, as a terminal that reports focus
/// says. One that doesn't report it is taken to have it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Focus {
    /// The window is the one being used.
    #[default]
    In,
    /// The user is in another window.
    Out,
}

/// A page shown in place of the conversation and the writing area.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Page {
    /// Every key.
    Keys,
    /// The meter's row for every model call.
    Status,
    /// The places the session can be rewound to, and what going back to one would do.
    Rewind(RewindPage),
    /// The user's notes about the project.
    Notes(NotesPage),
    /// The models the session can change to.
    Models(Box<ModelPage>),
    /// What becomes of the conversation when another model goes on.
    Switch(Box<SwitchPage>),
    /// Halter's settings.
    Settings(Box<SettingsPage>),
    /// What Halter changed in the session.
    Changes(Box<ChangesPage>),
    /// The session's background jobs, or what one of them printed.
    Jobs(Box<JobsPage>),
    /// The helpers that the session has asked.
    Helpers(Box<HelpersPage>),
    /// Whether the session may close, though jobs run.
    Closing(Box<ClosingPage>),
    /// What happened in the session.
    Report(Box<ReportPage>),
    /// The faults that the last inspection showed.
    Inspection(Box<InspectionPage>),
    /// The pages of the project.
    Pages(Box<PagesPage>),
}

/// What the session is doing, as far as the screen needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Activity {
    /// No prompt runs: it is the user's turn.
    Idle,
    /// A prompt runs, and its model call started at this time with no text back yet.
    /// A model on this machine says how far it is until then.
    Waiting(Timestamp, Option<ModelProgress>),
    /// A prompt runs, and text is coming back or a step runs.
    Working,
    /// The session was opened again on a prompt that never ended, and nothing of it runs until
    /// the user says what to do with it.
    CutOff,
}

/// Whose model inspects the session's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InspectorModel {
    /// The session's own.
    Own,
    /// The one of a profile that the policy file names, which may be anywhere.
    Another,
}

impl InspectorModel {
    /// Whose model `inspector` is in a session on the model `own`.
    pub(crate) fn of(inspector: &ModelSettings, own: &ModelSettings) -> InspectorModel {
        if inspector == own {
            InspectorModel::Own
        } else {
            InspectorModel::Another
        }
    }
}

/// What the steps of the check have in place of a tool call's id.
const CHECK_STEP: &str = "check";

/// What stands in front of the command in the steps of the check.
pub(crate) const CHECK_START: &str = "check ";

/// What follows the command in the step of one that ran outside the sandbox.
const OUTSIDE_THE_SANDBOX: &str = " (outside the sandbox)";

/// When the check runs, for the user who names one.
pub(crate) const CHECK_RUNS: &str = "Halter runs it before the next turn and each time the model \
                                     says that it is done, so it has to be safe to repeat.";

/// The result of a run of the check that nobody saw end.
const CHECK_CUT_OFF: &str = "Halter stopped before the check ended";

/// The note when a copy reached no clipboard.
const NOT_COPIED: &str = "Nothing was copied, because this terminal ignores programs that copy. Hold fn and drag to select.";

/// Everything the screen draws.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate fact about the screen, and no two of them form a state machine"
)]
pub(crate) struct State {
    /// The conversation so far.
    pub(crate) items: Items,
    /// The skills the user can call by typing their names.
    pub(crate) skills: Vec<SkillCommand>,
    /// The text being written.
    pub(crate) writing: TextArea<'static>,
    /// What the session is doing.
    pub(crate) activity: Activity,
    /// The model that inspects the work, or why none can, in a sentence.
    pub(crate) inspector: Result<InspectorModel, String>,
    /// How many model calls the inspection that runs has made, or none while none runs.
    pub(crate) inspecting: Option<u32>,
    /// When the first try of the latest model call that failed ended.
    call_failing_since: Option<Timestamp>,
    /// The wait for a model that can't be reached, while there is one.
    pub(crate) model_wait: Option<ModelWait>,
    /// The meter's row for the latest model call, if there was one.
    pub(crate) meter: Option<MeterRow>,
    /// The last request whose cache the next model call can read, if there is one.
    pub(crate) cache_use: Option<CacheUse>,
    /// How long that cache still lasted when the screen last looked.
    seen_cache_time: Option<CacheTime>,
    /// The model the session was changed to while it is open, or none.
    changed_model: Option<ModelFacts>,
    /// What the last run of the check said of the work, until the next prompt or run.
    pub(crate) check_said: Option<CheckSaid>,
    /// Whether the last run of the check has bash's `pipefail`.
    check_has_pipefail: bool,
    /// Whether Ctrl+C was pressed once with nothing to stop or clear, so a second press quits.
    pub(crate) quit_armed: bool,
    /// Whether Esc was pressed once while Halter works, so a second press stops it.
    pub(crate) stop_armed: bool,
    /// Whether the last key asked for the command that is written, which can't run yet.
    command_held: bool,
    /// Whether Esc was pressed once with nothing running or typed, so a second press shows the
    /// places to rewind to.
    pub(crate) rewind_armed: bool,
    /// The rewind the user chose, until the session has done it or said why it can't.
    rewinding: Option<RewindTo>,
    /// What the start screen says under its table.
    pub(crate) start_says: Vec<String>,
    /// Whether the user changed the policy file from the settings page, or opened it there, so
    /// that a new session may go by other settings than this one.
    pub(crate) settings_changed: bool,
    /// Whether the user allowed only local models in this session or no longer, once they did.
    keeps_to_local: Option<bool>,
    /// Why the session takes no prompt, when it takes none.
    held: Option<HeldPrompts>,
    /// Whether the session is to open again for a key that came since it read its own.
    has_new_key: bool,
    // Whether opening again may stop the jobs that run, and how long the machine slept beside them.
    beside_jobs: BesideJobs,
    // The MCP servers that the user switched on or off on this screen. The record's line for one
    // can come later, since a rewind that is under way comes first.
    servers_switched: BTreeMap<String, bool>,
    /// Who answers a call that needs a decision, once the user switched it in the open session.
    who_answers: Option<WhenAsked>,
    /// The MCP servers that the user approved on the settings page.
    servers_approved: BTreeSet<String>,
    // The hooks that the user switched on this screen, the last one last, for the same reason.
    hooks_switched: Vec<SwitchedHook>,
    // The skills that the user switched on this screen, by name, for the same reason.
    skills_switched: BTreeMap<String, SessionSkill>,
    // The words that the user gave tools of MCP servers on this screen, for the same reason.
    tools_given: BTreeMap<String, ToolWord>,
    // The session that was asked for, until it takes this one's place or can't start.
    replaced_by: Option<ReplacedBy>,
    /// The model that the user picked, while the one of now writes its notes for it.
    picked_once_notes_are_written: Option<Box<Picked>>,
    /// Whether the model of now has been asked for its notes for the one that was picked.
    has_notes_for_the_next: bool,
    // What the user turned on that the session gets once no page is open and nothing runs.
    joining: BTreeSet<Addition>,
    /// What the session has as it was before a change that it gets only once it is opened again.
    pub(crate) outdated: BTreeSet<Addition>,
    // The model that the user picked, which the session gets under the same conditions.
    picked: Option<Box<Picked>>,
    /// The key that the user pasted, while its provider is asked about it.
    pub(crate) key_test: Option<KeyTest>,
    /// What runs of the questions to Hugging Face and of the downloads from there.
    pub(crate) hub: HubWork,
    /// How far the download is, as it was last looked at.
    pub(crate) loading: Option<Loading>,
    /// The model to go on with once the rewind that is under way is done.
    after_the_rewind: Option<Box<Picked>>,
    /// The model that the new session is to go on with, which takes this one's place.
    for_new_session: Option<Box<Picked>>,
    // Whether the user has asked to leave, while the session still closes.
    leaving: bool,
    /// The wait before the send key counts after a rewind.
    pub(crate) after_rewind: Option<AfterRewind>,
    /// Messages sent while Halter works that it has not read yet, oldest first.
    pub(crate) waiting: Vec<Waiting>,
    /// What the last key asked of the screen itself, until the screen has done it.
    pub(crate) screen_action: Option<ScreenAction>,
    /// A short note on what the last key did, for the status line, until the next key or the
    /// next step.
    pub(crate) note: Option<String>,
    /// How far a snapshot that is still storing files got, until it is done or the next step.
    pub(crate) storing: Option<SnapshotProgress>,
    /// How far the copy of the workspace is, as the session last said. None where there is none.
    pub(crate) copy: Option<CopyState>,
    /// What the session last said the checkpoint store holds, or why its last snapshot could not
    /// be taken.
    pub(crate) store: Result<Option<Box<StoreSummary>>, CheckpointFailure>,
    /// The first line of the conversation shown, when the user has scrolled up, or none while
    /// the screen follows the newest line.
    pub(crate) scrolled_to: Option<usize>,
    // The conversation's lines and the rows it had at the last draw, which scrolling counts in.
    last_view: ConversationView,
    /// The row of the conversation that the keys go to, or none while they go to the writing area.
    chosen_row: Option<Heading>,
    /// How much of each step the conversation shows.
    pub(crate) view: View,
    /// The theme the user chose.
    pub(crate) theme: ThemeName,
    /// How much colour the terminal shows, which can stand in the way of the chosen theme.
    pub(crate) colour_support: ColourSupport,
    /// The terminal's background, which the auto theme matches.
    pub(crate) background: Shade,
    /// Whether the window has the user's attention.
    pub(crate) focus: Focus,
    /// The characters the terminal can show.
    pub(crate) glyphs: Glyphs,
    /// Whether the terminal's bell rings, from /bell.
    pub(crate) bell: Bell,
    /// Who writes the titles of the parts of the work.
    pub(crate) step_titles: StepTitles,
    /// Whether a page opens in the browser by itself.
    pub(crate) open_pages: OpenPages,
    /// The page shown in place of the conversation and the writing area, if any.
    pub(crate) page: Option<Page>,
    /// The model picker while the add-key form stands in its place.
    key_picker: Option<Box<ModelPage>>,
    /// The settings as the user left them to pick the advisor.
    settings_left: Option<Box<SettingsPage>>,
    /// The first line of the page shown, for a window too short to show all of it. The screen
    /// keeps it within the page as it draws.
    pub(crate) page_top: usize,
    /// Whether the whole page fitted at the last draw.
    pub(crate) page_fits: bool,
    // The row of the open list that Enter picks.
    chosen: usize,
    // The files that the text names.
    named: NamedFiles,
    // Every name that was picked from the list or came with a message, for one that comes back.
    picked_names: BTreeSet<String>,
    // The files of the list behind an `@`, while it is open.
    listed: Option<Listed>,
    // The byte of the `@` whose name the last key changed, which has the list open.
    naming_at: Option<usize>,
    // The byte of the `@` whose list the user closed.
    list_closed: Option<usize>,
    // Whether the text is sent once its files are read.
    send_held: bool,
    // What was dropped or is taken from the clipboard and is not in the text yet.
    arriving: Vec<Arriving>,
    // How many things were ever on their way into the text.
    arrivals: u64,
    // The pictures that came from the clipboard, by their names in the messages.
    from_clipboard: BTreeMap<String, PickedFile>,
    // What pastes and clicks asked for, until the screen has passed it on.
    asked: VecDeque<Action>,
    /// The time when the screen last looked at the clock.
    pub(crate) now: Timestamp,
    // The picture that was clicked and when, until a second click can no longer follow.
    clicked_picture: Option<(SavedPicture, Timestamp)>,
    // Each heading waits for a possible double-click to select its text.
    clicked_headings: VecDeque<(Heading, Timestamp)>,
    // The screen rows that open something, as last drawn.
    heading_rows: Vec<HeadingRow>,
    // An item's index and the signed offset from its first row to the viewport top after reflow.
    keep_step_in_sight: Option<(usize, isize)>,
    // The screen rows of each picture at the last draw.
    picture_rows: Vec<PictureRow>,
    /// Whether a picture can be opened in a viewer here.
    pub(crate) has_viewer: bool,
    // Each line of the record that the conversation shows, by its `seq`, with the newest item once it
    // was shown.
    newest_items: Vec<(u64, usize)>,
    // The parts of the work, as the lines of the record make them.
    run_parts: RunParts,
    // The screen rows a click copies from at the last draw, each with its text and what it is.
    copy_rows: Vec<CopyRow>,
    /// The text the user selected with the mouse, shown highlighted until the next key, click
    /// or scroll.
    pub(crate) selection: Option<Selection>,
    // Whether the left button went down off a copy icon and is still down, so a drag selects.
    dragging: bool,
    // The last left press, with when it came and how many came at that spot in quick turn.
    last_press: Option<(Spot, Timestamp, u8, Option<Heading>)>,
    // The screen's text at the last draw, which a selection is read from.
    screen_text: ScreenText,
    // The conversation's top line and the screen's size at the last draw, which a selection
    // was made on.
    selection_layout: Option<(usize, (usize, usize))>,
    /// Whether Halter has the mouse, so a click reaches it. Left to the terminal, nothing
    /// offers a click.
    pub(crate) clicks: bool,
    // The item to keep at the top after the view changed while scrolled up.
    keep_at_top: Option<usize>,
    /// What the whole session had used at the end of its latest prompt, or where that was cut
    /// off.
    pub(crate) session_totals: Option<Totals>,
    /// What became of the project's AGENTS.md, once the session has started.
    pub(crate) instructions: Option<ProjectInstructions>,
    /// How many of the user's notes went with the first message.
    pub(crate) notes_sent: usize,
    // Whether the last item is a reply whose text is still streaming, with no reply line yet.
    streaming: bool,
    // Every recorded line, which the meter is worked out from.
    lines: Vec<Line>,
    // How many of them were there before this Halter opened the session.
    earlier_lines: usize,
    /// How many background jobs run.
    pub(crate) jobs_running: usize,
    /// The roles of the helpers that run now, one for each.
    pub(crate) helpers_running: Vec<HelperRole>,
    // The notices from before the session started, which no line of the record holds.
    opening_notices: Vec<String>,
    // When the running prompt began, for its time at the end.
    prompt_started: Option<Timestamp>,
    // The folder the session works in, which an edit's path is relative to.
    workspace: PathBuf,
    // The tool calls of the latest reply, by id, with their names and inputs.
    calls: Vec<Call>,
    // The edit that is running, which its diff is worked out from once it ends.
    running_edit: Option<RunningEdit>,
    // How many notes the model proposed that the end of a prompt has yet to tell of.
    notes_proposed: usize,
    /// The gate's question shown in place of the writing area, until it is answered.
    pub(crate) question: Option<GateQuestion>,
    /// The prompt that was cut off, shown in place of the writing area until the user says what
    /// happens to it.
    pub(crate) cut_off: Option<CutOffPrompt>,
    // The session's id from line 0.
    session_id: String,
    // The session's boundary from line 0, which each process that takes it over starts from.
    first_boundary: Option<Boundary>,
    // The boundary the session runs under now, which says what a stopped command could reach.
    boundary: Option<Boundary>,
    // Every prompt and message sent from this screen, oldest first, for Up and Down.
    sent: Vec<String>,
    // The long pastes of this screen and of the session's record, for the messages sent.
    long_pastes: LongPastes,
    // Where Up and Down have got to in `sent`, if they have been pressed since the last send.
    recall: Option<Recall>,
    // A compaction that the user asked for, until the next turn.
    to_compact: Option<ToCompact>,
    // Whether the latest prompt has a compaction in it.
    is_compacted: bool,
    // Whether the last key sent something, so the next press of the send key can be one too many.
    just_sent: bool,
}

/// A compaction that the user asked for.
struct ToCompact {
    // What the model has to keep in its notes.
    keep: Option<String>,
    // Whether the session knows of it. One that takes the place of an open session does not.
    is_told: bool,
}

/// Where Up and Down have got to among the texts sent before.
struct Recall {
    // The text of `sent` shown in the writing area.
    index: usize,
    // What was being written before the first Up, which Down past the newest brings back.
    draft: String,
}

/// A tool call as the model wrote it.
struct Call {
    id: String,
    name: String,
    input: String,
    // The command a shell call runs, kept for the gate's question about it.
    command: Option<String>,
    // The file an edit names, kept for an edit that fails before it starts.
    path: Option<String>,
}

/// What the end of a prompt says about the one note that the model proposed in it.
const ONE_NOTE_PROPOSED: &str = "The model proposed a note about this project. Type /notes to \
    read it. No session is sent it before you keep it.";

/// What an edit's diff is worked out from.
struct RunningEdit {
    old_text: String,
    new_text: String,
    before_sha256: Option<String>,
    after_sha256: Option<String>,
    /// Its diff as the file stood when the edit started.
    early_diff: Option<EditDiff>,
}

/// A rewind that was just done. Its page closes by itself and the writing area may hold the prompt
/// that was taken back, so a send key meant for the page would send it.
#[derive(Debug, Default)]
pub(crate) struct AfterRewind {
    /// Since when the writing area has been in sight again.
    pub(crate) shown_at: Option<Timestamp>,
}

impl State {
    /// A state with an empty conversation and an empty writing area.
    #[expect(
        clippy::too_many_lines,
        reason = "it does one thing, with a line for each field"
    )]
    pub(crate) fn new() -> State {
        State {
            items: Items::default(),
            skills: Vec::new(),
            writing: TextArea::default(),
            activity: Activity::Idle,
            inspector: Ok(InspectorModel::Own),
            inspecting: None,
            call_failing_since: None,
            model_wait: None,
            meter: None,
            cache_use: None,
            seen_cache_time: None,
            changed_model: None,
            check_said: None,
            check_has_pipefail: false,
            quit_armed: false,
            stop_armed: false,
            command_held: false,
            question: None,
            cut_off: None,
            session_id: String::new(),
            first_boundary: None,
            boundary: None,
            sent: Vec::new(),
            long_pastes: LongPastes::default(),
            recall: None,
            to_compact: None,
            is_compacted: false,
            just_sent: false,
            waiting: Vec::new(),
            screen_action: None,
            rewind_armed: false,
            rewinding: None,
            start_says: Vec::new(),
            settings_changed: false,
            keeps_to_local: None,
            held: None,
            has_new_key: false,
            beside_jobs: BesideJobs::default(),
            servers_switched: BTreeMap::new(),
            who_answers: None,
            servers_approved: BTreeSet::new(),
            hooks_switched: Vec::new(),
            skills_switched: BTreeMap::new(),
            tools_given: BTreeMap::new(),
            replaced_by: None,
            picked_once_notes_are_written: None,
            has_notes_for_the_next: false,
            joining: BTreeSet::new(),
            outdated: BTreeSet::new(),
            picked: None,
            key_test: None,
            hub: HubWork::new(),
            loading: None,
            after_the_rewind: None,
            for_new_session: None,
            leaving: false,
            after_rewind: None,
            note: None,
            storing: None,
            copy: None,
            store: Ok(None),
            scrolled_to: None,
            last_view: ConversationView::default(),
            chosen_row: None,
            view: View::default(),
            theme: ThemeName::default(),
            colour_support: ColourSupport::default(),
            background: Shade::default(),
            focus: Focus::default(),
            glyphs: Glyphs::default(),
            bell: Bell::On,
            step_titles: StepTitles::default(),
            open_pages: OpenPages::On,
            page: None,
            key_picker: None,
            settings_left: None,
            page_top: 0,
            page_fits: true,
            chosen: 0,
            named: NamedFiles::default(),
            picked_names: BTreeSet::new(),
            listed: None,
            naming_at: None,
            list_closed: None,
            send_held: false,
            arriving: Vec::new(),
            arrivals: 0,
            from_clipboard: BTreeMap::new(),
            asked: VecDeque::new(),
            now: Timestamp::UNIX_EPOCH,
            clicked_picture: None,
            clicked_headings: VecDeque::new(),
            heading_rows: Vec::new(),
            keep_step_in_sight: None,
            picture_rows: Vec::new(),
            has_viewer: false,
            newest_items: Vec::new(),
            run_parts: RunParts::default(),
            copy_rows: Vec::new(),
            selection: None,
            dragging: false,
            last_press: None,
            screen_text: ScreenText::default(),
            selection_layout: None,
            clicks: true,
            keep_at_top: None,
            session_totals: None,
            instructions: None,
            notes_sent: 0,
            streaming: false,
            lines: Vec::new(),
            jobs_running: 0,
            helpers_running: Vec::new(),
            earlier_lines: 0,
            opening_notices: Vec::new(),
            prompt_started: None,
            workspace: PathBuf::new(),
            calls: Vec::new(),
            running_edit: None,
            notes_proposed: 0,
        }
    }

    /// Takes in one event from the session.
    pub(crate) fn take_event(&mut self, event: Event) {
        // A new line in the record is a new step, which the status line's hints follow. Line 0
        // or the line of a session opened again comes as the screen opens, so a note from opening
        // stays until the first real step. So does the note that says what a switch of the mode did.
        if let Event::Recorded(line) = &event
            && !matches!(
                line.entry,
                Entry::SessionStarted(_) | Entry::SessionResumed { .. }
            )
            && !matches!(&line.entry, Entry::SessionChanged(change) if change.when_asked.is_some())
        {
            self.note = None;
            self.storing = None;
        }
        match event {
            Event::Recorded(line) => self.take_line(line),
            Event::MessageDelta { text, .. } => {
                self.text_arrived(text);
            }
            Event::ModelProgress(now) => {
                if let Activity::Waiting(_, progress) = &mut self.activity {
                    *progress = Some(now);
                }
            }
            Event::ToolOutput {
                call_seq,
                text,
                bytes_skipped,
            } => self.take_output(call_seq, &text, bytes_skipped),
            Event::CheckpointProgress(done) => {
                self.storing = (done.stored < done.files).then_some(done);
            }
            Event::WorkspaceCopy(copy) => self.copy = copy,
            Event::CheckpointStore(told) => {
                self.storing = None;
                self.store = told;
            }
            Event::RewindPreview { to, receipt } => {
                let own = self.halter_home();
                let receipt = Box::new(without_own_folders(&receipt, own.as_deref()));
                match &mut self.page {
                    Some(Page::Rewind(page)) => page.would(to, receipt),
                    Some(Page::Switch(page)) => page.would(to, receipt),
                    _ => {}
                }
            }
            Event::RewindDifferences { to, differences } => {
                if let Some(Page::Rewind(page)) = &mut self.page
                    && let Some(place) = page.differences_read(to, differences.as_ref().err())
                    && let Ok(differences) = differences
                {
                    self.screen_action = Some(ScreenAction::Differences { place, differences });
                }
            }
            Event::Changes(changes) => {
                if let Some(Page::Report(_)) = &self.page {
                    let changes = changes.as_deref().map_err(untouched_text);
                    let report = report_text(&self.lines, changes);
                    if let Some(Page::Report(page)) = &mut self.page {
                        page.told(report);
                    }
                } else if let Some(Page::Changes(page)) = &mut self.page {
                    page.told(changes);
                }
            }
            Event::NotesDone => {
                if let Some(picked) = self.picked_once_notes_are_written.take() {
                    self.replaced_by = None;
                    self.has_notes_for_the_next = true;
                    self.picked = Some(picked);
                }
            }
            Event::RewindRefused { to, why } => self.rewind_was_refused(to, why),
            // An explorer's calls are told of too, and nothing shows them.
            Event::HelperProgress { calls, .. } => {
                if let Some(so_far) = &mut self.inspecting {
                    *so_far = calls;
                }
            }
            Event::InspectionDone(end) => self.inspection_done(end),
        }
    }

    /// Says that the session did not go back to `to`: on the page that asked, or in a note when the
    /// user chose the rewind and has left that page.
    fn rewind_was_refused(&mut self, to: RewindTo, why: RewindRefused) {
        let chosen = self
            .rewinding
            .take_if(|rewinding| *rewinding == to)
            .is_some();
        let keeps_model = chosen && self.after_the_rewind.take().is_some();
        match &mut self.page {
            Some(Page::Rewind(page)) => page.cannot(to, why, running_jobs(&self.lines)),
            Some(Page::Switch(page)) => page.cannot(to, why),
            Some(
                Page::Keys
                | Page::Status
                | Page::Notes(_)
                | Page::Models(_)
                | Page::Settings(_)
                | Page::Changes(_)
                | Page::Jobs(_)
                | Page::Helpers(_)
                | Page::Closing(_)
                | Page::Report(_)
                | Page::Pages(_)
                | Page::Inspection(_),
            )
            | None
                if chosen =>
            {
                let model = if keeps_model {
                    " This session keeps its model."
                } else {
                    ""
                };
                self.note = Some(format!("Halter didn't rewind, because {why}.{model}"));
            }
            // What it would do was asked, and the user has left the page since.
            Some(
                Page::Keys
                | Page::Status
                | Page::Notes(_)
                | Page::Models(_)
                | Page::Settings(_)
                | Page::Changes(_)
                | Page::Jobs(_)
                | Page::Helpers(_)
                | Page::Closing(_)
                | Page::Report(_)
                | Page::Pages(_)
                | Page::Inspection(_),
            )
            | None => {}
        }
    }

    /// Shows a session opened again as it was left, from its whole record.
    ///
    /// The conversation is the one the session is on, drawn as it was while it ran. The meter
    /// and the session's totals take in every line, since those of a branch that a rewind left
    /// were paid for too. A prompt with no end is cut off, and waits for the user.
    pub(crate) fn show_earlier(&mut self, lines: &[Line]) {
        self.show_path(lines);
        // A rewind can bring back a text that an earlier rewind left.
        for line in lines {
            if let Entry::PromptStarted { text, pasted, .. }
            | Entry::UserMessage { text, pasted, .. } = &line.entry
            {
                self.long_pastes.take_recorded(text, pasted);
            }
        }
        for line in active_path(lines) {
            if let Entry::PromptStarted { text, attached, .. }
            | Entry::UserMessage { text, attached, .. } = &line.entry
            {
                self.sent.push(words_that_come_back(text, attached));
                for file in attached {
                    // A picture of another session can have the same name.
                    self.from_clipboard.remove(&file.path);
                    self.picked_names.insert(file.path.clone());
                }
            }
        }
        self.lines = lines.to_vec();
        self.count_what_runs();
        self.earlier_lines = lines.len();
        self.meter = meter_now(&self.lines);
        self.cache_use = cache_in_use(&self.lines);
        // What the screen says of an opened session is read from its whole record.
        self.changed_model = None;
    }

    /// The model the session goes by, which was `opened_with` this one.
    pub(crate) fn model<'a>(&'a self, opened_with: &'a ModelFacts) -> &'a ModelFacts {
        self.changed_model.as_ref().unwrap_or(opened_with)
    }

    /// Shows the session that this screen showed until now, opened again, from its whole record.
    /// Up and Down go through the same texts as before.
    pub(crate) fn show_again(&mut self, lines: &[Line]) {
        let (sent, recall) = (std::mem::take(&mut self.sent), self.recall.take());
        let from_clipboard = std::mem::take(&mut self.from_clipboard);
        self.show_earlier(lines);
        self.sent = sent;
        self.recall = recall;
        self.from_clipboard = from_clipboard;
    }

    /// Shows the conversation that the session `lines` is on, in a state that shows none of it
    /// yet.
    fn show_path(&mut self, lines: &[Line]) {
        let mut before = None;
        let path = active_path(lines);
        for &line in &path {
            self.show_line(lines, before, line);
            before = Some(line);
        }
        if !lines.is_empty() {
            self.session_totals = Some(session_totals(lines));
        }
        // Prompts that ended and questions that were asked before have nothing to ring for.
        self.screen_action = None;
        // The session asks about hosts and folders again when a command wants them, so only a
        // question about a command or a call is still open.
        let question = self
            .question
            .take()
            .filter(|question| !matches!(question.asking, Asking::Hosts | Asking::Folder));
        if self.activity != Activity::Idle {
            self.cut_off = self.cut_off_prompt(&path, question.as_ref());
            self.activity = Activity::CutOff;
            self.model_wait = None;
        }
        self.run_parts = RunParts::default();
        self.run_parts.read_on(&path, self.step_titles);
        self.arrange_parts();
    }

    /// Puts the items into the parts of the work they belong to.
    fn arrange_parts(&mut self) {
        let item_of = |seq| item_of(&self.newest_items, seq);
        let work = self.run_parts.shown(&self.items, item_of, self.runs());
        self.items.set_work(work);
    }

    /// Takes in which files a part of the work changed, or none when nobody can tell.
    pub(crate) fn part_read(
        &mut self,
        of: &FilesOfPart,
        read: &Result<Option<PartChanges>, CheckpointFailure>,
    ) {
        self.run_parts.files_read(of, read);
        self.arrange_parts();
    }

    /// Takes in which files the command of a step changed, or none when nobody can tell or it changed none.
    pub(crate) fn step_read(
        &mut self,
        of: &FilesOfStep,
        read: Result<Option<StepFiles>, CheckpointFailure>,
    ) {
        self.run_parts.step_read(of, read);
        self.keep_the_top_row();
        self.arrange_parts();
    }

    /// Takes in what became of the checkboxes of a prompt, or none when nobody can tell or it has none.
    pub(crate) fn list_read(
        &mut self,
        of: &ListOfPrompt,
        read: Result<Option<CheckboxFile>, CheckpointFailure>,
    ) {
        self.run_parts.list_read(of, read);
        self.arrange_parts();
    }

    /// The prompt that `path` ends in the middle of, waiting on `question` if that is open. The
    /// state is the one its last line left.
    fn cut_off_prompt(
        &self,
        path: &[&Line],
        question: Option<&GateQuestion>,
    ) -> Option<CutOffPrompt> {
        let number = path.iter().rev().find_map(|line| match line.entry {
            Entry::PromptStarted { prompt, .. } => Some(prompt),
            _ => None,
        })?;
        // A process that opened the session and left the prompt as it was adds only its own line,
        // one for each job that was cut off, and one for each setting that the user changed
        // meanwhile. A job can also end by itself while the prompt does something else.
        let last_line = path.iter().rfind(|line| {
            !matches!(
                line.entry,
                Entry::SessionResumed { .. }
                    | Entry::JobEnded { .. }
                    | Entry::SessionChanged(_)
                    | Entry::RewindStarted { .. }
                    | Entry::Rewound { .. }
            )
        })?;
        // Only the prompt's own last line is missing after a call that is not tried again.
        let gave_up = matches!(
            last_line.entry,
            Entry::ModelCallFailed {
                retry_in_ms: None,
                ..
            }
        );
        let last_item = self
            .items
            .iter()
            .rfind(|item| !matches!(item, Item::Rewound { .. } | Item::Notice { .. }));
        let doing = match (question, last_item, self.activity) {
            (Some(question), _, _) => Some(Doing::Question(question.short.clone())),
            (
                None,
                Some(Item::Command {
                    command, end: None, ..
                }),
                _,
            ) => Some(Doing::Command(command.clone())),
            (
                None,
                Some(Item::Edit {
                    path, end: None, ..
                }),
                _,
            ) => Some(Doing::Edit(path.clone())),
            (None, _, Activity::Waiting(..)) if !gave_up => Some(Doing::ModelCall),
            (None, _, _) => None,
        };
        let asked = question.and(path.iter().rev().find_map(|line| match &line.entry {
            Entry::ApprovalRequested {
                call_id, question, ..
            } => Some((call_id.clone(), question.clone())),
            _ => None,
        }));
        Some(CutOffPrompt {
            number,
            last_line: last_line.ts,
            doing,
            question: asked,
            open: false,
            shown_at: None,
            stop_armed: false,
        })
    }

    /// How many seconds the session's prompts ran, those of the branches it left too. A prompt
    /// that was cut off ran up to its last line.
    pub(crate) fn seconds_run(&self) -> u64 {
        let mut seconds = 0;
        let mut started: Option<Timestamp> = None;
        let mut before: Option<&Line> = None;
        for line in &self.lines {
            if let (Some(before), Some(start)) = (before, started) {
                started = start.checked_add(time_away(before, line)).ok();
            }
            if let Entry::PromptStarted { .. } = line.entry {
                // The prompt before it was cut off, and a rewind left it that way.
                if let (Some(before), Some(start)) = (before, started) {
                    seconds += seconds_between(start, before.ts);
                }
                started = Some(line.ts);
            }
            if let (Entry::PromptEnded { .. }, Some(start)) = (&line.entry, started) {
                seconds += seconds_between(start, line.ts);
                started = None;
            }
            before = Some(line);
        }
        match (before, started) {
            (Some(last), Some(start)) => seconds + seconds_between(start, last.ts),
            _ => seconds,
        }
    }

    fn take_line(&mut self, line: Line) {
        if let Entry::Rewound { .. } = line.entry {
            // The user may be typing a key on the page of models, and the rest of it would land
            // in the writing area.
            if !matches!(self.page, Some(Page::Models(_))) {
                self.page = None;
                self.drop_key_picker();
            }
            self.rewinding = None;
            self.after_rewind = Some(AfterRewind::default());
            self.picked = self.picked.take().or(self.after_the_rewind.take());
        }
        // Taken out so that the state can change while the line before is read.
        let mut lines = std::mem::take(&mut self.lines);
        if let Entry::Rewound {
            target,
            kind: RewindKind::FilesAndConversation | RewindKind::Conversation,
            ..
        } = line.entry
        {
            lines.push(line);
            self.go_back_to(target, &lines);
            self.lines = lines;
            self.cache_use = cache_in_use(&self.lines);
            return;
        }
        self.show_line(&lines, lines.last(), &line);
        if let (Entry::SessionResumed { .. }, Some(cut_off)) = (&line.entry, &mut self.cut_off) {
            cut_off.open = true;
        }
        let ends_a_call = matches!(
            line.entry,
            Entry::AssistantMessage { .. }
                | Entry::ModelCallFailed { .. }
                | Entry::ModelCallStopped { .. }
                | Entry::NotesWritten { .. }
                | Entry::PartTitled { .. }
                | Entry::HelperEnded { .. }
        );
        match line.entry {
            Entry::Compacted { .. } => self.just_sent = false,
            // The session compacts before a turn, so by now it has, unless it was not told yet.
            Entry::TurnStarted { .. } => {
                self.to_compact = self.to_compact.take().filter(|asked| !asked.is_told);
            }
            _ => {}
        }
        let changes_the_session = matches!(line.entry, Entry::SessionChanged(_));
        let changes_model =
            matches!(&line.entry, Entry::SessionChanged(change) if change.profile.is_some());
        let shortens_the_conversation = matches!(
            line.entry,
            Entry::ContextCleared { .. }
                | Entry::PicturesCleared { .. }
                | Entry::PicturesMissing { .. }
                | Entry::Compacted { .. }
        );
        let is_a_title = matches!(line.entry, Entry::PartTitled { .. });
        let changes_what_runs = matches!(
            line.entry,
            Entry::JobStarted { .. }
                | Entry::JobEnded { .. }
                | Entry::HelperStarted { .. }
                | Entry::HelperEnded { .. }
                | Entry::SessionResumed { .. }
        );
        lines.push(line);
        self.run_parts
            .read_on(&active_path(&lines), self.step_titles);
        self.lines = lines;
        self.arrange_parts();
        if changes_what_runs {
            self.count_what_runs();
        }
        self.job_recorded();
        self.helper_recorded();
        if changes_model {
            self.changed_model = profile_now(&self.lines).map(ModelFacts::of);
        }
        if ends_a_call || changes_model {
            self.meter = meter_now(&self.lines);
        }
        // The last call for a title ends after the prompt, whose line has the totals without it.
        if is_a_title {
            self.session_totals = Some(session_totals(&self.lines));
        }
        if ends_a_call || changes_the_session || shortens_the_conversation {
            self.cache_use = cache_in_use(&self.lines);
        }
    }

    /// How long the cache of the last request still lasts at `now`, for a session whose model was
    /// `opened_with` this one.
    ///
    /// It is none while Halter works, since each model call renews the cache, and so is told only
    /// while the session waits for the user. It is none too where no fixed time is known.
    pub(crate) fn cache_time(&self, opened_with: &ModelFacts, now: Timestamp) -> Option<CacheTime> {
        let waits = match self.activity {
            Activity::Idle | Activity::CutOff => true,
            Activity::Waiting(..) | Activity::Working => self.question.is_some(),
        };
        let used = self.cache_use.filter(|_| waits)?;
        Some(CacheTime::at(
            now,
            used,
            self.model(opened_with).cache_life?,
        ))
    }

    /// Whether the screen would tell another cache time at `now` than when this was last asked, so
    /// it has to be drawn again.
    pub(crate) fn cache_time_changed(&mut self, opened_with: &ModelFacts, now: Timestamp) -> bool {
        let time = self.cache_time(opened_with, now);
        std::mem::replace(&mut self.seen_cache_time, time) != time
    }

    /// Counts the jobs and helpers that run. Every frame shows them, and the record is too long to
    /// read for each.
    fn count_what_runs(&mut self) {
        self.jobs_running = running_jobs(&self.lines).len();
        self.helpers_running = running_helpers(&self.lines);
    }

    /// Shows the conversation as a rewind to the line `target` left it, which the last of the
    /// session's `lines` says is done. The prompt that was taken back is ready to be changed and
    /// sent again, unless something else is being written.
    fn go_back_to(&mut self, target: u64, lines: &[Line]) {
        self.is_compacted = false;
        self.items.clear();
        self.hide_heading_rows();
        self.chosen_row = None;
        self.keep_step_in_sight = None;
        self.newest_items.clear();
        let notices = std::mem::take(&mut self.opening_notices);
        self.add_notices(notices);
        self.activity = Activity::Idle;
        self.model_wait = None;
        self.cut_off = None;
        self.prompt_started = None;
        self.notes_proposed = 0;
        self.check_said = None;
        // The record holds these, so the ones on the path come back with it.
        self.waiting.retain(|message| !message.recorded);
        // Other text is about to stand where the user selected some.
        self.selection = None;
        self.dragging = false;
        self.follow_the_newest();
        // The process that runs now keeps its boundary, whichever branch names it.
        let boundary = self.boundary.take();
        // So does the user's last switch, wherever the rewind goes.
        let who_answers = self.who_answers;
        self.show_path(lines);
        self.boundary = boundary;
        self.who_answers = who_answers;
        if let Some(cut_off) = &mut self.cut_off {
            cut_off.open = true;
        }
        let taken_back = lines.iter().find_map(|line| match &line.entry {
            Entry::PromptStarted { text, attached, .. } if line.parent == Some(target) => {
                Some(words_that_come_back(text, attached))
            }
            _ => None,
        });
        if let Some(text) = taken_back
            && (self.writing.is_empty() || std::mem::take(&mut self.command_held))
        {
            self.set_text(&text);
            self.read_files_again();
        }
    }

    /// Shows what `line` of the session `record` says happened, where `before` is the line before
    /// it in the conversation.
    fn show_line(&mut self, record: &[Line], before: Option<&Line>, line: &Line) {
        if let (Some(before), Some(started)) = (before, self.prompt_started) {
            self.prompt_started = started.checked_add(time_away(before, line)).ok();
        }
        match &line.entry {
            Entry::SessionStarted(manifest) => self.session_started(manifest),
            Entry::PromptStarted { text, attached, .. } => {
                self.prompt_recorded(line.ts, text, attached);
            }
            Entry::TurnStarted { .. } => {
                self.activity = Activity::Waiting(line.ts, None);
                self.place_read_messages();
            }
            Entry::AssistantMessage { blocks, .. } => self.reply_recorded(blocks),
            Entry::ModelCallFailed {
                attempt,
                failure,
                retry_in_ms,
                ..
            } => self.call_failed(record, line.ts, *attempt, failure, *retry_in_ms),
            Entry::ModelCallStopped { .. } => self.call_stopped(),
            Entry::ToolCallStarted {
                call_id,
                name,
                input,
                before_sha256,
                after_sha256,
                server,
                ..
            } => {
                let hashes = (before_sha256.as_deref(), after_sha256.as_deref());
                self.tell_of_the_web(record, line);
                self.drop_question_of(call_id);
                let name = called_name(name, server.as_ref());
                self.start_step(line.seq, line.ts, call_id, &name, input, hashes);
            }
            Entry::ToolCallFinished { .. } => self.call_ended(record, line),
            Entry::PromptEnded {
                end,
                prompt_totals,
                session_totals,
                ..
            } => self.prompt_ended(record, line, end, *prompt_totals, *session_totals),
            Entry::ContextCleared { .. }
            | Entry::PicturesCleared { .. }
            | Entry::PicturesMissing { .. }
            | Entry::Compacted { .. }
            | Entry::CheckpointFailed { .. }
            | Entry::JobStarted { .. }
            | Entry::JobEnded { .. }
            | Entry::Inspected { .. } => {
                self.is_compacted |= matches!(line.entry, Entry::Compacted { .. });
                // The record does not hold this line yet.
                if let Entry::JobEnded { job, .. } = &line.entry
                    && let Some(question) = &mut self.question
                    && running_jobs(record).iter().all(|running| running == job)
                {
                    question.no_job_runs();
                }
                self.tell_what_an_inspection_showed(record, line);
                if let Some(words) = notice_words(&line.entry) {
                    self.notice(words);
                }
            }
            Entry::UserMessage { text, attached, .. } => self.message_recorded(text, attached),
            // A guard's message is Halter's, not the person's, so it shows as a notice.
            Entry::GuardMessage { guard, .. } => self.notice(guard_words(*guard)),
            Entry::ApprovalRequested {
                call_id, question, ..
            } => self.ask(record, call_id, question),
            Entry::ApprovalReviewed { answer, .. } => self.question_reviewed(*answer),
            // However the question was answered, it is no longer open. The call's result line
            // shows how it ended.
            Entry::ApprovalDecided { .. } => self.question = None,
            Entry::SessionResumed { boundary, .. } => self.taken_over(boundary.as_deref()),
            Entry::Rewound {
                target,
                kind,
                receipt,
                workspace_after,
                ..
            } => {
                let place = rewind_receipt::place(record, *target);
                self.rewound(place, *kind, receipt, workspace_after.as_deref());
            }
            Entry::HookFinished { .. } => self.hook_ended(&line.entry),
            // A step shows only the first lines of its result.
            Entry::GitChecked { findings, .. } => {
                self.notice(crate::text_log::shown(&findings.for_the_user()));
            }
            // The page a change was made on says what it did. One of the model stays in the
            // conversation, since other words follow from here on.
            Entry::SessionChanged(change) => self.session_changed(record, line.seq, change),
            Entry::RewindStarted { .. }
            | Entry::NotesWritten { .. }
            | Entry::PartTitled { .. }
            | Entry::HelperStarted { .. }
            | Entry::HelperEnded { .. } => {}
            Entry::CheckStarted {
                command, pipefail, ..
            } => {
                self.check_has_pipefail = *pipefail;
                self.start_check(line.seq, line.ts, command);
            }
            Entry::CheckFinished { .. } => self.check_ended(&line.entry),
        }
        let newest = self.items.len().saturating_sub(1);
        self.newest_items.push((line.seq, newest));
    }

    /// Says what a web search sends, before the first call that uses the web.
    fn tell_of_the_web(&mut self, record: &[Line], line: &Line) {
        if is_first_web_call(record, line) {
            self.notice(WHAT_IS_SENT.to_owned());
        }
    }

    /// Says that a try of a call to the model failed, and drops what it had sent.
    fn call_failed(
        &mut self,
        record: &[Line],
        at: Timestamp,
        attempt: u32,
        failure: &ModelFailure,
        retry_in_ms: Option<u64>,
    ) {
        self.drop_streamed_reply();
        if attempt == 1 {
            self.call_failing_since = Some(at);
        }
        let model = profile_now(record).map(|now| &now.model);
        self.model_wait = retry_in_ms
            .filter(|_| attempt >= MAX_ATTEMPTS)
            .map(|wait| ModelWait {
                server: model.map_or_else(|| "the model".to_owned(), server_name),
                since: self.call_failing_since.unwrap_or(at),
                next_try_at: at
                    .checked_add(Duration::from_millis(wait))
                    .unwrap_or(Timestamp::MAX),
            });
        // The status line tells of each further wait, and an hour of them would fill the screen.
        if self.model_wait.is_some() && attempt > MAX_ATTEMPTS {
            return;
        }
        let variable = model.and_then(variable_with_key);
        let words = failed_call_words(attempt, failure, retry_in_ms, variable);
        self.notice(words);
    }

    /// Says that a call to the model was stopped, and drops what it had sent.
    fn call_stopped(&mut self) {
        self.drop_streamed_reply();
        self.model_wait = None;
        self.notice("The model call was stopped before the reply finished.".to_owned());
    }

    /// Says what the user changed in the open session, as far as no page said it already.
    fn session_changed(&mut self, record: &[Line], seq: u64, change: &SessionChange) {
        self.profile_changed(record, seq, change);
        self.check_changed(change);
        if let Some(who) = change.when_asked {
            self.who_answers = Some(who);
            if let Some(boundary) = &mut self.boundary {
                boundary.when_asked = Some(who);
            }
        }
    }

    /// Says that the session goes on with another model, when `change`, from the line `seq` of
    /// `record`, has a profile that names one.
    fn profile_changed(&mut self, record: &[Line], seq: u64, change: &SessionChange) {
        let earlier = record.partition_point(|earlier| earlier.seq < seq);
        let old = profile_now(&record[..earlier]).map(|profile| &profile.model.id);
        let new = change.profile.as_ref().map(|new| &new.settings.model.id);
        if let (Some(old), Some(new)) = (old, new)
            && old != new
        {
            self.notice(crate::text_log::shown(&format!(
                "You switched from {old} to {new}."
            )));
        }
    }

    /// Says that a hook after a call failed, since the step of an edit does not show the text of its
    /// result.
    fn hook_ended(&mut self, entry: &Entry) {
        if let Some(words) = failure_after_a_call(entry) {
            self.notice(crate::text_log::shown(&words));
        }
    }

    /// Halter's home, when the session's commands could write to folders in it.
    fn halter_home(&self) -> Option<PathBuf> {
        let boundary = self.boundary.as_ref()?;
        boundary
            .halter_home(&self.session_id)
            .map(Path::to_path_buf)
    }

    /// Takes in what line 0 says about the session.
    fn session_started(&mut self, manifest: &Manifest) {
        self.session_id.clone_from(&manifest.session_id);
        self.workspace = PathBuf::from(&manifest.workspace);
        self.instructions.clone_from(&manifest.project_instructions);
        self.notes_sent = crate::text_log::notes_sent(manifest);
        self.first_boundary.clone_from(&manifest.boundary);
        self.boundary.clone_from(&manifest.boundary);
    }

    /// Takes in the boundary of a process that took the session over, which its line names only
    /// when it differs from line 0's.
    fn taken_over(&mut self, boundary: Option<&Boundary>) {
        self.boundary = boundary.or(self.first_boundary.as_ref()).cloned();
        self.who_answers = None;
        if self.check_runs() {
            self.end_step(
                CHECK_STEP,
                StepEnd {
                    status: ToolStatus::Unknown,
                    exit_code: None,
                    duration_ms: None,
                    output: CHECK_CUT_OFF.to_owned(),
                    bytes_left_out: 0,
                    result: None,
                    passed: false,
                    picture: None,
                    page: None,
                    outside_source: None,
                },
            );
        }
    }

    /// Adds a step for a run of the user's check.
    fn start_check(&mut self, seq: u64, at: Timestamp, command: &str) {
        self.check_said = None;
        self.items.push(Item::Command {
            mark: marks::CHECK,
            call_id: CHECK_STEP.to_owned(),
            seq,
            command: format!("{CHECK_START}{command}"),
            label: format!("{CHECK_START}{}", self.label_of(command)),
            started: at,
            live: String::new(),
            end: None,
        });
    }

    /// Closes the question about the call `call_id`, if it is open. A resume can go on with a call
    /// without an answer to the question from before.
    fn drop_question_of(&mut self, call_id: &str) {
        if self
            .question
            .as_ref()
            .is_some_and(|it| it.call_id == call_id)
        {
            self.question = None;
        }
    }

    /// Takes in the `line` that says how a tool call ended. The lines before it are in `record`.
    fn call_ended(&mut self, record: &[Line], line: &Line) {
        if let Entry::ToolCallFinished {
            call_id,
            status,
            output,
            exit_code,
            duration_ms,
            bytes_left_out,
            pictures,
            page,
            ..
        } = &line.entry
        {
            self.drop_question_of(call_id);
            let is_of_a_job = |call: &Call| call.id == *call_id && call.name == "job";
            let is_done = *status == ToolStatus::Completed && self.calls.iter().any(is_of_a_job);
            let is_app = page.as_ref().is_some_and(|page| page.kind == PageKind::App);
            // A record that is opened again has lines after this one too.
            let earlier = record.partition_point(|one| one.seq < line.seq);
            let outside_source = is_app.then(|| outside_source(&record[..earlier])).flatten();
            self.end_call(
                call_id,
                StepEnd {
                    status: *status,
                    exit_code: *exit_code,
                    duration_ms: *duration_ms,
                    output: output.clone(),
                    bytes_left_out: *bytes_left_out,
                    result: is_done
                        .then(|| result_of_a_job(record, line, output))
                        .flatten(),
                    passed: false,
                    picture: pictures.last().cloned(),
                    page: page.as_deref().cloned(),
                    outside_source,
                },
            );
        }
    }

    /// Takes in how a run of the user's check ended.
    fn check_ended(&mut self, entry: &Entry) {
        let Entry::CheckFinished {
            status,
            output,
            exit_code,
            duration_ms,
            bytes_left_out,
            ..
        } = entry
        else {
            return;
        };
        let result = self.end_step(
            CHECK_STEP,
            StepEnd {
                status: *status,
                exit_code: *exit_code,
                duration_ms: *duration_ms,
                output: output.clone(),
                bytes_left_out: *bytes_left_out,
                result: None,
                passed: false,
                picture: None,
                page: None,
                outside_source: None,
            },
        );
        self.check_said = Some(CheckSaid::new(*status, *exit_code, result));
    }

    /// Whether the last run of the check has no end.
    fn check_runs(&self) -> bool {
        self.items.iter().rev().any(|item| {
            matches!(
                item,
                Item::Command { mark, end: None, .. } if *mark == marks::CHECK
            )
        })
    }

    /// Says what the user made the check, when `change` holds that.
    fn check_changed(&mut self, change: &SessionChange) {
        let words = match &change.check {
            None => return,
            Some(CheckSetting::Command(command)) => format!(
                "The check is {} now. {CHECK_RUNS}",
                crate::text_log::shown(command)
            ),
            Some(CheckSetting::Off) => "The check is off.".to_owned(),
        };
        self.check_said = None;
        self.notice(words);
    }

    /// Asks the session to make `setting` its check, unless it is the check already.
    fn set_check(&mut self, setting: CheckSetting) -> Option<Action> {
        let now = check_now(&self.lines);
        let holds = match &setting {
            CheckSetting::Command(command) => now == Some(command),
            CheckSetting::Off => now.is_none(),
        };
        if holds {
            self.show_check();
            return None;
        }
        Some(Action::Change(SessionChange {
            check: Some(setting),
            ..SessionChange::default()
        }))
    }

    /// Says what the session's check is.
    fn show_check(&mut self) {
        self.note = Some(match check_now(&self.lines) {
            Some(command) => format!("The check is {command}. /check off takes it away."),
            None => "There is no check. Name one as in /check make test.".to_owned(),
        });
    }

    /// Shows what a rewind to `place` did, and warns when it changed files and there is no
    /// snapshot `after` it.
    fn rewound(&mut self, place: String, kind: RewindKind, receipt: &Receipt, after: Option<&str>) {
        self.items.push(Item::Rewound {
            place,
            kind,
            receipt: Box::new(without_own_folders(receipt, self.halter_home().as_deref())),
        });
        if cannot_be_undone(receipt, after) {
            self.notice(NO_UNDO.to_owned());
        }
    }

    /// Adds a line of Halter's own to the conversation, where it stays.
    pub(crate) fn notice(&mut self, text: String) {
        self.items.push(Item::Notice { text });
    }

    /// Closes the prompt that `line` of the session `record` ended, with its end and totals.
    fn prompt_ended(
        &mut self,
        record: &[Line],
        line: &Line,
        end: &EndReason,
        prompt_totals: Totals,
        session_totals: Totals,
    ) {
        self.session_totals = Some(session_totals);
        let ts = line.ts;
        let seconds = seconds_between(self.prompt_started.take().unwrap_or(ts), ts);
        self.end_prompt(Item::End {
            end: end.clone(),
            totals: prompt_totals,
            seconds,
        });
        if seconds > LONG_PROMPT_SECONDS || self.focus == Focus::Out {
            self.ring();
        }
        match std::mem::take(&mut self.notes_proposed) {
            0 => {}
            1 => self.notice(ONE_NOTE_PROPOSED.to_owned()),
            count => self.notice(format!(
                "The model proposed {count} notes about this project. Type /notes to read them. \
                 No session is sent one before you keep it."
            )),
        }
        if seconds > REPORTED_PROMPT_SECONDS {
            self.report_shortly(record, line);
        }
    }

    /// Puts the short form of the report in the conversation, below a prompt that ended with `last` in
    /// the session `record`.
    fn report_shortly(&mut self, record: &[Line], last: &Line) {
        // The record of a session opened again goes on after it.
        let earlier = record.partition_point(|line| line.seq < last.seq);
        let mut lines = record[..earlier].to_vec();
        lines.push(last.clone());
        self.notice(short_form(&session_report(&lines, None)));
    }

    /// Puts a whole reply in the place of the one that was streamed.
    fn reply_recorded(&mut self, blocks: &[Block]) {
        self.drop_streamed_reply();
        self.model_wait = None;
        self.activity = Activity::Working;
        let text = reply_text(blocks);
        if !text.is_empty() {
            self.items.push(Item::Reply { text });
        }
        self.calls = calls(blocks);
    }

    /// Adds a step for a call that is starting. `name` is the tool's, with its server's in front.
    fn start_step(
        &mut self,
        seq: u64,
        at: Timestamp,
        call_id: &str,
        name: &str,
        input: &Value,
        (before_sha256, after_sha256): (Option<&str>, Option<&str>),
    ) {
        let text = |field: &str| input[field].as_str().unwrap_or_default().to_owned();
        let item = match name {
            "edit" => {
                let (old_text, new_text) = (text("old_text"), text("new_text"));
                let early_diff = after_sha256.and_then(|after| {
                    let hashes = EditHashes {
                        before: before_sha256,
                        after,
                    };
                    let path = self.workspace.join(text("path"));
                    early_diff(&path, &old_text, &new_text, &hashes)
                });
                self.running_edit = Some(RunningEdit {
                    old_text,
                    new_text,
                    before_sha256: before_sha256.map(str::to_owned),
                    after_sha256: after_sha256.map(str::to_owned),
                    early_diff,
                });
                Item::Edit {
                    call_id: call_id.to_owned(),
                    path: text("path"),
                    diff: None,
                    end: None,
                }
            }
            _ => self.command_item(seq, at, call_id, name, input),
        };
        self.items.push(item);
    }

    /// The step of a call to any other tool than the edit.
    fn command_item(
        &self,
        seq: u64,
        at: Timestamp,
        call_id: &str,
        name: &str,
        input: &Value,
    ) -> Item {
        let text = |field: &str| input[field].as_str().unwrap_or_default();
        let command = match name {
            "shell" => text("command").to_owned(),
            "job" => job_input::asked_for(input).unwrap_or_else(|| format!("{name} {input}")),
            PROPOSE_NOTE => format!("{name} {}", text("text")),
            EXPLORE | ASK_ADVISOR => format!("{name} {}", text("question")),
            VIEW => format!("{name} {}", asked_for(input)),
            SHOW => format!("{name} {}", show_tool::asked_for(input)),
            COPY_OUT => format!("{name} {} to {}", text("from"), text("to")),
            RUN_OUTSIDE => format!("{}{OUTSIDE_THE_SANDBOX}", text("command")),
            PUSH if input["force"] == true => format!("{name} {} with force", text("branch")),
            BREW_INSTALL => format!("{name} {}", text("formula")),
            PUSH => format!("{name} {}", text("branch")),
            _ => format!("{name} {input}"),
        };
        Item::Command {
            mark: match name {
                "shell" | RUN_OUTSIDE => marks::COMMAND,
                VIEW => marks::PICTURE,
                SHOW => marks::PAGE,
                _ => marks::TOOL,
            },
            call_id: call_id.to_owned(),
            seq,
            label: match name {
                "shell" => self.label_of(&command),
                RUN_OUTSIDE => format!("{}{OUTSIDE_THE_SANDBOX}", self.label_of(text("command"))),
                _ => command.clone(),
            },
            command,
            started: at,
            live: String::new(),
            end: None,
        }
    }

    /// The shell command `command` as short as a person still knows it by.
    fn label_of(&self, command: &str) -> String {
        command_label(command, &self.workspace.to_string_lossy())
    }

    /// Takes in that a tool call ended.
    fn end_call(&mut self, call_id: &str, ended: StepEnd) {
        let is_done = ended.status == ToolStatus::Completed;
        self.end_step(call_id, ended);
        // Calls run in their order, and a provider can give two of them one id.
        if let Some(ended) = self.calls.iter().position(|call| call.id == call_id) {
            let call = self.calls.remove(ended);
            if call.name == PROPOSE_NOTE && is_done {
                self.notes_proposed += 1;
            }
        }
    }

    /// Puts a tool call's end on its step, or adds a step for a call that never started. Gives how
    /// its command went, or none when it ran none to its end.
    fn end_step(&mut self, call_id: &str, mut ended: StepEnd) -> Option<CommandResult> {
        let running_edit = self.running_edit.take();
        let pipefail = self.check_has_pipefail;
        // Only a step still running is matched, since a provider may use an id again on a
        // later turn.
        let running = self.items.iter().rposition(|item| match item {
            Item::Command { call_id: id, .. } | Item::Edit { call_id: id, .. } => {
                item.runs() && id == call_id
            }
            Item::Prompt { .. }
            | Item::Reply { .. }
            | Item::NotRun { .. }
            | Item::Notice { .. }
            | Item::Rewound { .. }
            | Item::Message { .. }
            | Item::End { .. } => false,
        });
        let step = running.and_then(|index| match self.items.change(index) {
            Item::Command {
                mark, command, end, ..
            } => {
                let is_completed = ended.status == ToolStatus::Completed;
                // Only a command has an exit code, and the check is one.
                let ran = match *mark {
                    marks::COMMAND => {
                        let own = command.strip_suffix(OUTSIDE_THE_SANDBOX).unwrap_or(command);
                        Some(Cow::Borrowed(own))
                    }
                    marks::CHECK => command
                        .strip_prefix(CHECK_START)
                        .map(|check| as_run(check, pipefail)),
                    _ => None,
                };
                if let Some(ran) = ran {
                    let code = ended.exit_code.filter(|_| is_completed);
                    ended.result = code.map(|code| CommandResult::new(&ran, code, &ended.output));
                    let verdict = ended.result.map(|result| result.verdict);
                    ended.passed = verdict == Some(CommandVerdict::Passed);
                } else {
                    ended.passed = is_completed;
                }
                if *mark == marks::PICTURE {
                    ended.output = shown_to_a_person(&ended.output);
                }
                Some((end, None))
            }
            Item::Edit {
                path, diff, end, ..
            } => Some((end, Some((path.as_str(), diff)))),
            _ => None,
        });
        let Some((end, edit)) = step else {
            self.add_unstarted_step(call_id, ended);
            return None;
        };
        if let (Some((path, diff)), Some(change)) = (edit, running_edit)
            && ended.status == ToolStatus::Completed
            && let Some(after) = &change.after_sha256
        {
            let hashes = EditHashes {
                before: change.before_sha256.as_deref(),
                after,
            };
            *diff = Some(edit_diff(
                &self.workspace.join(path),
                &change.old_text,
                &change.new_text,
                &hashes,
                change.early_diff,
            ));
        }
        let result = ended.result;
        *end = Some(ended);
        result
    }

    /// Adds a piece of a running command's output to its step, keeping only the newest part.
    /// Output dropped before the piece is marked on a line of its own, so the pieces either
    /// side of the gap are never joined into a line the command didn't print.
    fn take_output(&mut self, call_seq: u64, text: &str, bytes_skipped: u64) {
        let running = self.items.iter().rposition(
            |item| matches!(item, Item::Command { seq, end: None, .. } if *seq == call_seq),
        );
        if let Some(index) = running
            && let Item::Command { live, .. } = self.items.change(index)
        {
            if bytes_skipped > 0 {
                // Writing to a String never fails.
                let _ = write!(live, "\n… {bytes_skipped} bytes skipped\n");
            }
            live.push_str(text);
            if live.len() > LIVE_BYTES {
                let mut start = live.len() - LIVE_BYTES;
                while !live.is_char_boundary(start) {
                    start += 1;
                }
                live.drain(..start);
            }
        }
    }

    /// Adds the step for a call that ended without starting: an edit refused before it
    /// touched the file, or a call that never ran.
    fn add_unstarted_step(&mut self, call_id: &str, ended: StepEnd) {
        let call = self.calls.iter().find(|call| call.id == call_id);
        let item = match call {
            Some(Call {
                name,
                path: Some(path),
                ..
            }) if name == "edit" && ended.status == ToolStatus::Failed => Item::Edit {
                call_id: call_id.to_owned(),
                path: path.clone(),
                diff: None,
                end: Some(ended),
            },
            _ => Item::NotRun {
                name: call.map_or_default(|call| call.name.clone()),
                input: call.map_or_default(|call| call.input.clone()),
                reason: ended.output,
                status: ended.status,
            },
        };
        self.items.push(item);
    }

    /// Whether a prompt runs, so it can be stopped and takes messages.
    pub(crate) fn runs(&self) -> bool {
        match self.activity {
            Activity::Idle | Activity::CutOff => false,
            Activity::Waiting(..) | Activity::Working => true,
        }
    }

    /// Whether something on screen tells the time that has passed, so the screen redraws each
    /// second.
    pub(crate) fn counting(&self) -> bool {
        if let Some(Page::Jobs(page)) = &self.page {
            return page.counting();
        }
        match self.activity {
            Activity::Idle => false,
            Activity::Waiting(..) | Activity::CutOff => true,
            Activity::Working if self.model_wait.is_some() => true,
            // A notice can come while a step runs, as when a job starts or ends.
            Activity::Working => matches!(
                self.items
                    .iter()
                    .rfind(|item| !matches!(item, Item::Notice { .. })),
                Some(Item::Command { end: None, .. } | Item::Edit { end: None, .. })
            ),
        }
    }

    /// Adds `text` to the reply that is streaming, or starts one with it.
    fn text_arrived(&mut self, text: String) {
        self.activity = Activity::Working;
        self.model_wait = None;
        match self.items.last() {
            Some(Item::Reply { .. }) if self.streaming => {
                let newest = self.items.len() - 1;
                if let Item::Reply { text: so_far } = self.items.change(newest) {
                    so_far.push_str(&text);
                }
            }
            _ => self.items.push(Item::Reply { text }),
        }
        self.streaming = true;
    }

    /// Removes the reply that was streaming, if there is one. The reply line, if any, takes
    /// its place.
    fn drop_streamed_reply(&mut self) {
        if std::mem::take(&mut self.streaming) {
            self.items.pop();
        }
    }

    /// Takes in one key press, and says what it asks of the session, if anything.
    pub(crate) fn take_key(&mut self, key: KeyEvent) -> Option<Action> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        let just_sent = std::mem::take(&mut self.just_sent);
        self.just_sent = just_sent && key.code == KeyCode::Enter;
        if key.code == KeyCode::BackTab && (self.question.is_some() || self.page.is_none()) {
            self.ask_to_switch_mode();
            return None;
        }
        if self.question.is_some() {
            return self.key_in_question(key);
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        // Pressed again over the question whether to quit, they say yes to it.
        if let Some(Page::Closing(page)) = &self.page
            && *page.closes_for() == ClosesFor::Leaving
            && control
            && matches!(key.code, KeyCode::Char('c' | 'd'))
        {
            return self.key_in_closing(KeyCode::Char('y'));
        }
        if let Some(
            Page::Rewind(_)
            | Page::Notes(_)
            | Page::Models(_)
            | Page::Switch(_)
            | Page::Settings(_)
            | Page::Jobs(_)
            | Page::Helpers(_)
            | Page::Closing(_)
            | Page::Report(_)
            | Page::Pages(_)
            | Page::Inspection(_),
        ) = &self.page
            && !control
        {
            // Some terminals send Option and an arrow as Alt and a letter.
            if key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
                return self.key_in_list(key.code);
            }
            return None;
        }
        if self.page.is_some() && !self.key_in_page(key.code, control) {
            return None;
        }
        self.selection = None;
        let quit_armed = std::mem::take(&mut self.quit_armed);
        let stop_armed = std::mem::take(&mut self.stop_armed);
        let command_held = std::mem::take(&mut self.command_held);
        let rewind_armed = std::mem::take(&mut self.rewind_armed);
        let send_held = std::mem::take(&mut self.send_held);
        self.note = None;
        if let Some(cut_off) = &mut self.cut_off {
            let ends_armed = std::mem::take(&mut cut_off.stop_armed);
            if !passes_the_cut_off_bar(key.code, control) {
                return self.key_in_cut_off_bar(key.code, control, ends_armed);
            }
        }
        if let ControlFlow::Break(asked) = self.key_at_a_row(key) {
            return asked;
        }
        if key.code == KeyCode::Esc && self.picked_once_notes_are_written.take().is_some() {
            self.not_replaced("you stopped its notes for the next one.");
            return Some(Action::Cancel);
        }
        if key.code == KeyCode::Esc && send_held {
            self.leave_out_awaited();
            return None;
        }
        if key.code == KeyCode::Esc && !self.runs() && self.writing.is_empty() {
            self.escape_at_rest(rewind_armed);
            return None;
        }
        // The note under a command that has to wait says to stop Halter this way.
        if key.code == KeyCode::Esc && self.runs() && (command_held || stop_armed) {
            return self.escape(stop_armed);
        }
        self.key_in_writing(key, quit_armed, stop_armed)
    }

    /// Has the mode switched, unless the session is about to close: the switch would be lost with it.
    fn ask_to_switch_mode(&mut self) {
        match self.gives_way_to() {
            Some(replaced_by) => self.note = Some(replaced_by.under_way().to_owned()),
            None => self.screen_action = Some(ScreenAction::SwitchMode),
        }
    }

    /// Esc with nothing running or typed asks for a second press, and the second press shows the
    /// places to rewind to. A session with no conversation has none.
    fn escape_at_rest(&mut self, armed: bool) {
        if armed {
            self.open_rewind();
        } else {
            self.rewind_armed = self.has_conversation();
        }
    }

    /// What keeps the session from being rewound or replaced now, in a sentence.
    fn busy_with(&self) -> Option<&'static str> {
        // The session starts a prompt from a message that came just as the last one ended.
        let about_to_run = self.waiting.iter().any(|message| !message.recorded);
        if self.runs() || about_to_run {
            return Some("Halter is still working. Press esc twice to stop it.");
        }
        if let Some(replaced_by) = self.replaced_by {
            return Some(replaced_by.under_way());
        }
        self.rewinding
            .is_some()
            .then_some("Halter is still busy with the last rewind.")
    }

    /// Shows the places the session can be rewound to, or says why there is none.
    fn open_rewind(&mut self) {
        if let Some(busy) = self.busy_with() {
            self.note = Some(busy.to_owned());
            return;
        }
        match rewind_targets(&self.lines) {
            Err(why) => self.note = Some(format!("Halter can't rewind: {why}.")),
            Ok(targets) => match RewindMenu::new(&targets, &self.lines) {
                Some(menu) => self.open_page(Page::Rewind(RewindPage::new(menu))),
                None => self.note = Some("There is no prompt to go back to yet.".to_owned()),
            },
        }
    }

    /// Takes a key while a page is shown that is a list with keys of its own.
    fn key_in_list(&mut self, code: KeyCode) -> Option<Action> {
        match &self.page {
            Some(Page::Rewind(_)) => self.key_in_rewind(code),
            Some(Page::Notes(_)) => {
                self.key_in_notes(code);
                None
            }
            Some(Page::Models(_)) => {
                self.key_in_models(code);
                None
            }
            Some(Page::Switch(_)) => self.key_in_switch(code),
            Some(Page::Settings(_)) => self.key_in_settings(code),
            Some(Page::Jobs(_)) => self.key_in_jobs(code),
            Some(Page::Helpers(_)) => {
                self.key_in_helpers(code);
                None
            }
            Some(Page::Closing(_)) => self.key_in_closing(code),
            Some(Page::Report(_)) => {
                self.key_in_report(code);
                None
            }
            Some(Page::Inspection(_)) => self.key_in_inspection(code),
            Some(Page::Pages(_)) => self.key_in_pages(code),
            Some(Page::Keys | Page::Status | Page::Changes(_)) | None => None,
        }
    }

    /// Shows the report, and asks what the snapshots say when the session can compare them now.
    fn open_report(&mut self) -> Option<Action> {
        let busy = self.busy_with().is_some();
        let why = if busy {
            "Halter compares the files only between prompts"
        } else {
            "Halter is still comparing the files"
        };
        let report = report_text(&self.lines, Err(why.to_owned()));
        self.open_page(Page::Report(Box::new(ReportPage::new(report))));
        (!busy).then_some(Action::ReadChanges)
    }

    /// Takes a key while the report is shown.
    fn key_in_report(&mut self, code: KeyCode) {
        let Some(Page::Report(page)) = &mut self.page else {
            return;
        };
        self.note = None;
        match page.take_key(code) {
            report_page::Asked::Nothing => {}
            report_page::Asked::Close => self.page = None,
            report_page::Asked::Open(seq) => self.open_conversation_at(seq),
            report_page::Asked::Read(text) => {
                self.screen_action = Some(ScreenAction::ReadText(text));
            }
            report_page::Asked::NoOneLine => {
                self.note =
                    Some("This row comes from no one place in the conversation.".to_owned());
            }
        }
    }

    /// Shows the conversation with what the line `seq` of the record brought at the top, or what stands
    /// before that when a rewind took it out.
    fn open_conversation_at(&mut self, seq: u64) {
        let after = self.newest_items.partition_point(|(line, _)| *line <= seq);
        let shown = after.checked_sub(1).map(|index| self.newest_items[index]);
        self.page = None;
        self.keep_at_top = shown.map(|(_, item)| item);
        if let Some((_, item)) = shown {
            self.items.open_around(item, self.view);
        }
        if shown.is_none_or(|(line, _)| line != seq) {
            self.note = Some(
                "A rewind took this out of the conversation. It stood after what is at the top now."
                    .to_owned(),
            );
        }
    }

    /// Takes a key while the notes page is shown.
    fn key_in_notes(&mut self, code: KeyCode) {
        let Some(Page::Notes(page)) = &mut self.page else {
            return;
        };
        self.note = None;
        match page.take_key(code) {
            notes_page::Asked::Nothing => {}
            notes_page::Asked::Close => self.page = None,
            notes_page::Asked::Answer(note, answer) => {
                self.ask_of_notes(NotesAsk::Answer(note, answer));
            }
            notes_page::Asked::Edit(note) => self.ask_of_notes(NotesAsk::Edit(note)),
            notes_page::Asked::NotInSight => {
                self.note = Some("Make the window bigger to keep this note.".to_owned());
            }
        }
    }

    fn ask_of_notes(&mut self, ask: NotesAsk) {
        self.screen_action = Some(ScreenAction::Notes(ask));
    }

    /// Shows the notes as the project's file has them now, in place of what the notes page
    /// showed or on a new one.
    pub(crate) fn show_notes(&mut self, notes: Vec<ListedNote>) {
        match &mut self.page {
            Some(Page::Notes(page)) => page.changed(notes),
            Some(
                Page::Keys
                | Page::Status
                | Page::Rewind(_)
                | Page::Models(_)
                | Page::Switch(_)
                | Page::Settings(_)
                | Page::Changes(_)
                | Page::Jobs(_)
                | Page::Helpers(_)
                | Page::Closing(_)
                | Page::Report(_)
                | Page::Pages(_)
                | Page::Inspection(_),
            )
            | None => {
                self.open_page(Page::Notes(NotesPage::new(notes)));
            }
        }
    }

    /// Takes a key while the page of models is shown.
    fn key_in_models(&mut self, code: KeyCode) {
        let Some(Page::Models(page)) = &mut self.page else {
            return;
        };
        self.note = None;
        let is_for_the_advisor = page.is_for_the_advisor();
        let asked = page.take_key(code);
        if !page.is_testing_a_key() {
            self.key_test = None;
        }
        if !page.waits_for_the_hub() {
            self.hub.stop_asking();
        }
        match asked {
            model_page::Asked::Nothing => {}
            model_page::Asked::Close if is_for_the_advisor => self.return_to_settings(),
            model_page::Asked::Close => self.page = None,
            model_page::Asked::Use(picked) if is_for_the_advisor => {
                self.return_to_settings();
                self.screen_action = Some(ScreenAction::Settings(SettingsAsk::NameAdvisor(picked)));
            }
            model_page::Asked::Use(picked) => {
                self.page = None;
                self.pick(picked);
            }
            model_page::Asked::FindAgain if is_for_the_advisor => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::ShowForTheAdvisor));
            }
            model_page::Asked::FindAgain => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::Show(None)));
            }
            model_page::Asked::ManageKeys => {
                self.screen_action = Some(ScreenAction::Settings(SettingsAsk::NamedKeys));
            }
            model_page::Asked::AddAccount(provider) => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::AddAccount(provider)));
            }
            model_page::Asked::Edit => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::Edit));
            }
            model_page::Asked::TestKey(of, key) => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::TestKey(of, key)));
            }
            model_page::Asked::Hub(ask) => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::Hub(ask)));
            }
            model_page::Asked::Download(ask) => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::Download(ask)));
            }
            model_page::Asked::NotInSight => {
                self.note = Some("Make the window bigger to answer this.".to_owned());
            }
        }
    }

    /// Shows what the session can change to, or takes the one model that `name` stands for.
    pub(crate) fn show_models(&mut self, choices: ModelChoices, name: Option<&str>) {
        let Some(now) = profile_now(&self.lines) else {
            // Asked again once the session's first line is here, moments after the screen is up.
            let name = name.map(str::to_owned);
            self.screen_action = Some(ScreenAction::Models(ModelsAsk::Show(name)));
            return;
        };
        let mut page = ModelPage::new(now.clone(), choices);
        let held = self.held.as_ref().filter(|_| !self.has_new_key);
        page.held = held.map(HeldPrompts::on_the_page);
        page.set_loading(self.loading.clone());
        match name.map(|name| page.clone().named(name)) {
            None => self.open_page(Page::Models(Box::new(page))),
            Some(Named::Page(page)) => self.open_page(Page::Models(page)),
            Some(Named::One(picked)) => self.pick(picked),
        }
    }

    /// Shows the `page` where the user picks the advisor, in the place of the settings.
    pub(crate) fn show_models_for_the_advisor(&mut self, page: ModelPage) {
        if let Some(Page::Settings(settings)) = self.page.take() {
            self.settings_left = Some(settings);
        }
        self.open_page(Page::Models(Box::new(page)));
    }

    /// Goes back from the choice of an advisor to the row that led there.
    fn return_to_settings(&mut self) {
        self.page = None;
        if let Some(settings) = self.settings_left.take() {
            self.open_page(Page::Settings(settings));
        }
    }

    /// Takes in the model that the session is to go on with. A prompt that runs ends on the one it
    /// has.
    fn pick(&mut self, picked: Box<Picked>) {
        self.after_the_rewind = None;
        let profile = &picked.profile;
        let id = plain(&profile.model.id);
        let is_same = |now: &Profile| {
            is_one_model(&now.model, &profile.model)
                && now.model.effort == profile.model.effort
                && now.model.key == profile.model.key
                && now.model.api_key_env == profile.model.api_key_env
                && crate::stored_keys::address(&now.model)
                    == crate::stored_keys::address(&profile.model)
        };
        if profile_now(&self.lines).is_some_and(is_same) {
            self.picked = None;
            match picked.counts {
                PickedFor::NewSessionsToo => {
                    self.screen_action = Some(ScreenAction::Models(ModelsAsk::Keep));
                }
                PickedFor::ThisSession => {
                    self.note = Some(format!("This session uses {id} already."));
                }
            }
            return;
        }
        let is_another =
            profile_now(&self.lines).is_some_and(|now| !is_one_model(&now.model, &profile.model));
        if !is_another || self.busy_with().is_some() {
            self.go_on_with(picked);
            return;
        }
        match SwitchPage::about(picked, &self.lines, self.now) {
            Ok(page) => {
                // One that waited for the prompt's end gives way to this one, also when the user
                // stays with the model of now.
                self.picked = None;
                self.open_page(Page::Switch(Box::new(page)));
            }
            Err(picked) => self.go_on_with(picked),
        }
    }

    /// Takes in what Hugging Face answered, for the page that asked.
    pub(crate) fn take_hub_answer(&mut self, answer: HubAnswer) {
        if let Some(Page::Models(page)) = &mut self.page {
            page.take_hub_answer(answer);
        }
    }

    /// Takes in how far the download is, and says whether that shows.
    pub(crate) fn set_loading(&mut self, loading: Option<Loading>) -> bool {
        if self.loading == loading {
            return false;
        }
        if let Some(Page::Models(page)) = &mut self.page {
            page.set_loading(loading.clone());
        }
        self.loading = loading;
        true
    }

    /// Goes back to the conversation, below which the download that has begun shows how far it is.
    pub(crate) fn download_began(&mut self) {
        self.page = None;
    }

    /// Tells the user that the download `ended`. Returns the model that came instead when the page of
    /// models is shown and can be made anew with it.
    pub(crate) fn download_ended(&mut self, ended: Result<Came, String>) -> Option<Came> {
        let is_shown_and_idle = match (&ended, &mut self.page) {
            (Ok(_), Some(Page::Models(page))) => page.a_model_came(),
            _ => false,
        };
        match ended {
            Ok(came) if is_shown_and_idle => return Some(came),
            Ok(came) => self.tell_of_the_download(came.in_full()),
            Err(why) => self.tell_of_the_download(why),
        }
        None
    }

    /// Tells the user something of a download: on the page of downloads, when it is shown, or else
    /// in the conversation. A page that hides the conversation gets it as a note too.
    pub(crate) fn tell_of_the_download(&mut self, words: String) {
        let left = match &mut self.page {
            Some(Page::Models(page)) => page.say_of_the_download(words),
            _ => Some(words),
        };
        let Some(words) = left else {
            return;
        };
        if self.page.is_some() {
            self.note = Some(words.clone());
        }
        self.say(words);
    }

    /// Says `words` in the conversation, or on the start screen before there is one, which shows no
    /// notices.
    pub(crate) fn say(&mut self, words: String) {
        if self.has_conversation() {
            self.notice(words);
        } else if !self.start_says.contains(&words) {
            self.start_says.push(words);
        }
    }

    /// The page of models, when it is shown.
    pub(crate) fn models_page(&mut self) -> Option<&mut ModelPage> {
        match &mut self.page {
            Some(Page::Models(page)) => Some(page),
            _ => None,
        }
    }

    /// The page that waits for the answer about a key, or none when something else is shown.
    fn page_of_the_key_test(&mut self) -> Option<&mut ModelPage> {
        match &mut self.page {
            Some(Page::Models(page)) if page.is_testing_a_key() => Some(page),
            _ => None,
        }
    }

    /// Takes in what became of the key for `provider` once it was tested. Returns what to say when
    /// the page that waited for it is to show that provider's models now.
    pub(crate) fn take_key_answer(
        &mut self,
        provider: &KnownProvider,
        saved: Result<(), String>,
    ) -> Option<String> {
        let said = saved.map(|()| self.key_saved(provider));
        match (said, self.page_of_the_key_test()) {
            (Err(why), Some(page)) => page.key_not_saved(why),
            (Ok(said), Some(_)) => return Some(said),
            (Ok(said) | Err(said), None) => self.note = Some(said),
        }
        None
    }

    /// Takes in that the user's key for `provider` is stored, and returns what to say of it. A
    /// session that would get this key opens again with it, since it read the old one when it began.
    fn key_saved(&mut self, provider: &KnownProvider) -> String {
        let name = provider.name;
        let owner = owner_of(provider);
        let is_ours = |now: &Profile| owner.is_some_and(|owner| is_key_of(&owner, &now.model));
        if !profile_now(&self.lines).is_some_and(is_ours) {
            return format!("The key for {name} is saved.");
        }
        self.has_new_key = true;
        self.beside_jobs.opening_again = OpeningAgain::AsksFirst;
        format!("The key for {name} is saved, and this session uses it from its next prompt on.")
    }

    /// Goes to the models of the provider called `name` on the page of models.
    pub(crate) fn show_provider(&mut self, name: &str) {
        if let Some(Page::Models(page)) = &mut self.page {
            page.open_provider(name);
        }
    }

    /// The models that will use a key once the current prompt or session has ended.
    pub(crate) fn queued_models(
        &self,
    ) -> impl Iterator<Item = &halter_core::profile::ModelSettings> {
        [
            &self.picked,
            &self.picked_once_notes_are_written,
            &self.after_the_rewind,
            &self.for_new_session,
        ]
        .into_iter()
        .filter_map(|picked| picked.as_ref().map(|picked| &picked.profile.model))
    }

    /// Changes to the model that was picked, with the whole conversation, once nothing runs.
    fn go_on_with(&mut self, picked: Box<Picked>) {
        if self.busy_with().is_some() || self.cut_off.is_some() {
            let id = plain(&picked.profile.model.id);
            self.note = Some(if self.cut_off.is_some() {
                format!("{id} takes over once the prompt that was cut off has ended.")
            } else {
                format!("{id} takes over when Halter is done with this prompt.")
            });
        }
        self.picked = Some(picked);
    }

    /// Takes a key while the question of what becomes of the conversation is shown.
    fn key_in_switch(&mut self, code: KeyCode) -> Option<Action> {
        let Some(Page::Switch(page)) = &mut self.page else {
            return None;
        };
        self.note = None;
        match page.take_key(code) {
            switch::Asked::Nothing => None,
            switch::Asked::Stay => {
                self.page = None;
                None
            }
            switch::Asked::Keep(picked) => {
                self.page = None;
                self.go_on_with(picked);
                None
            }
            switch::Asked::TryAgain(picked, to) => {
                self.page = None;
                self.after_the_rewind = Some(picked);
                Some(self.rewind_to(to))
            }
            switch::Asked::NewSession(picked) => {
                self.page = None;
                self.for_new_session = Some(picked);
                self.wait_for(ReplacedBy::NewSession);
                Some(Action::NewSession)
            }
        }
    }

    /// Starts the rewind `to`.
    fn rewind_to(&mut self, to: RewindTo) -> Action {
        // The session ends a prompt that was cut off before it goes back.
        if self.cut_off.take().is_some() {
            self.activity = Activity::Idle;
        }
        self.rewinding = Some(to);
        Action::Rewind(to)
    }

    /// The record of the session so far.
    pub(crate) fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// How the screen looks now.
    pub(crate) fn appearance(&self) -> Appearance {
        Appearance {
            theme: self.theme,
            view: self.view,
            bell: self.bell,
            step_titles: self.step_titles,
            open_pages: self.open_pages,
        }
    }

    /// Takes a key while the settings page is shown.
    fn key_in_settings(&mut self, code: KeyCode) -> Option<Action> {
        let look = self.appearance();
        let busy = self.busy_with();
        let Some(Page::Settings(page)) = &mut self.page else {
            return None;
        };
        self.note = None;
        // A question of the session's would stay out of sight while GitHub is waited for.
        if code == KeyCode::Enter
            && let Some(busy) = busy
            && page.return_waits_for_github(look)
        {
            self.note = Some(busy.to_owned());
            return None;
        }
        if page.is_broken() {
            match code {
                KeyCode::Up => self.page_top = self.page_top.saturating_sub(1),
                KeyCode::Down => self.page_top += 1,
                _ => {}
            }
        }
        let asked = page.take_key(code, look);
        if self.key_test.as_ref().is_some_and(|test| {
            test.account()
                .is_some_and(|name| !page.waits_for_key(test.provider().name, name))
        }) {
            self.key_test = None;
        }
        let ask = match asked {
            settings_page::Asked::Nothing => return None,
            settings_page::Asked::Close => {
                if !self.return_to_key_picker(None) {
                    self.page = None;
                }
                return None;
            }
            settings_page::Asked::Look(command) => return self.run_command(command),
            settings_page::Asked::StartNewSession => {
                if let Some(busy) = self.busy_with() {
                    self.note = Some(busy.to_owned());
                    return None;
                }
                self.page = None;
                return self.start_new();
            }
            settings_page::Asked::NotInSight => {
                self.note = Some("Make the window bigger to answer this.".to_owned());
                return None;
            }
            settings_page::Asked::NotRead => {
                let how = "Not all of it is in sight. Make the window bigger, or press d first.";
                self.note = Some(how.to_owned());
                return None;
            }
            settings_page::Asked::Change(shown, change) => SettingsAsk::Change(shown, change),
            settings_page::Asked::TakeBack(host) => SettingsAsk::TakeBack(host),
            settings_page::Asked::SwitchServer(name, on) => SettingsAsk::SwitchServer(name, on),
            settings_page::Asked::SwitchSkill(name, on) => SettingsAsk::SwitchSkill(name, on),
            settings_page::Asked::ShowSkill(skill) => SettingsAsk::ShowSkill(skill),
            settings_page::Asked::Review(it) => SettingsAsk::Review(it),
            settings_page::Asked::Approve(reviewed) => SettingsAsk::Approve(reviewed),
            settings_page::Asked::ReadServer(name) => SettingsAsk::ReadServer(name),
            settings_page::Asked::StartServer(server, with_credentials) => {
                SettingsAsk::StartServer(server, with_credentials)
            }
            settings_page::Asked::FindServer(config) => SettingsAsk::FindServer(config),
            settings_page::Asked::AddServer(server, replace) => {
                SettingsAsk::AddServer(server, replace)
            }
            settings_page::Asked::GitHub(ask) => SettingsAsk::GitHub(ask),
            settings_page::Asked::Copy(text, what) => {
                self.screen_action = Some(ScreenAction::Copy(text));
                self.note = Some(format!("Sent {what} to the clipboard."));
                return None;
            }
            settings_page::Asked::ApproveServer(server) => SettingsAsk::ApproveServer(server),
            settings_page::Asked::ShowInFull(text) => SettingsAsk::ShowInFull(text),
            settings_page::Asked::SwitchHook(hook, on) => SettingsAsk::SwitchHook(hook, on),
            settings_page::Asked::ShowScript(command) => SettingsAsk::ShowScript(command),
            settings_page::Asked::SetToolHere(name, word) => SettingsAsk::SetToolHere(name, word),
            settings_page::Asked::SwitchSearch(on) => SettingsAsk::SwitchSearch(on),
            settings_page::Asked::SwitchHere(change) => SettingsAsk::SwitchHere(change),
            settings_page::Asked::PickAdvisor => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::ShowForTheAdvisor));
                return None;
            }
            settings_page::Asked::OpenFile(line) => SettingsAsk::OpenFile(line),
            settings_page::Asked::ApiKey(ask) => SettingsAsk::ApiKey(ask),
        };
        self.screen_action = Some(ScreenAction::Settings(ask));
        None
    }

    /// Shows the settings as the policy file has them now, on the page that is open or on a new
    /// one, with what `said` says about them.
    pub(crate) fn show_settings(
        &mut self,
        file: PolicyFile,
        in_force: InForce,
        said: Option<String>,
    ) {
        let look = self.appearance();
        if let Some(Page::Settings(page)) = &mut self.page {
            page.file_is(file, in_force, said, look);
        } else {
            let page = SettingsPage::new(file, in_force);
            self.open_page(Page::Settings(Box::new(page)));
        }
    }

    /// Puts the add form in place of the current picker, without losing its model or search.
    pub(crate) fn show_model_key_form(&mut self, mut page: SettingsPage, provider: &str) -> bool {
        if !page.add_key_for_model(provider) || !matches!(&self.page, Some(Page::Models(_))) {
            return false;
        }
        let Some(Page::Models(picker)) = self.page.take() else {
            return false;
        };
        self.open_page(Page::Settings(Box::new(page)));
        self.key_picker = Some(picker);
        true
    }

    /// Returns from the add form. A saved account is highlighted, not applied.
    pub(crate) fn return_to_key_picker(&mut self, saved: Option<&str>) -> bool {
        let Some(mut picker) = self.key_picker.take() else {
            return false;
        };
        if let Some(name) = saved {
            picker.account_added(name);
        }
        self.open_page(Page::Models(picker));
        true
    }

    /// The settings page, while it is open.
    pub(crate) fn settings_page(&mut self) -> Option<&mut SettingsPage> {
        match &mut self.page {
            Some(Page::Settings(page)) => Some(page),
            _ => None,
        }
    }

    /// The MCP servers that the user switched off in the session.
    pub(crate) fn servers_off(&self) -> BTreeSet<String> {
        let mut servers_off = recorded_servers_off(&self.lines);
        for (server, is_on) in &self.servers_switched {
            if *is_on {
                servers_off.remove(server);
            } else {
                servers_off.insert(server.clone());
            }
        }
        servers_off
    }

    /// Takes in that the user approved the MCP server `name` as it is now.
    pub(crate) fn server_approved(&mut self, name: &str) {
        self.servers_approved.insert(name.to_owned());
    }

    /// The MCP servers that the user approved since the session was opened.
    pub(crate) fn servers_approved(&self) -> &BTreeSet<String> {
        &self.servers_approved
    }

    /// Takes in that the user switched the MCP server `name` on or off, and returns what tells
    /// the session.
    pub(crate) fn switch_server(&mut self, name: &str, on: bool) -> Action {
        let servers = BTreeMap::from([(name.to_owned(), on)]);
        self.servers_switched.extend(servers.clone());
        Action::Change(SessionChange {
            servers,
            ..SessionChange::default()
        })
    }

    /// Who the user switched the answers to in the open session, or none when they didn't.
    pub(crate) fn who_answers_switched(&self) -> Option<WhenAsked> {
        self.who_answers
    }

    /// Takes in that the user switched the answers to `who`, and returns what tells the session.
    pub(crate) fn switch_who_answers(&mut self, who: WhenAsked) -> Action {
        self.who_answers = Some(who);
        Action::Change(SessionChange {
            when_asked: Some(who),
            ..SessionChange::default()
        })
    }

    /// Whether the user switched `hook` on or off in the open session, or none when they did
    /// neither.
    pub(crate) fn hook_switched(&self, hook: &SetHook) -> Option<bool> {
        let mut switched = self.hooks_switched.iter().rev();
        switched
            .find(|switched| switched.hook == *hook)
            .map(|switched| switched.on)
            .or_else(|| recorded_hook_switch(self.lines_since_opened(), hook))
    }

    /// Takes in that the user switched `hook` on or off, and returns what tells the session.
    pub(crate) fn switch_hook(&mut self, hook: SetHook, on: bool) -> Action {
        let switched = SwitchedHook { hook, on };
        self.hooks_switched.push(switched.clone());
        Action::Change(SessionChange {
            hooks: vec![switched],
            ..SessionChange::default()
        })
    }

    /// The skills that the user switched on or off on this screen, by name.
    pub(crate) fn skills_switched(&self) -> &BTreeMap<String, SessionSkill> {
        &self.skills_switched
    }

    /// Takes in that the user switched `skill` off, which they can't call any more, and returns
    /// what tells the session.
    pub(crate) fn skill_is_off(&mut self, skill: OfferedSkill) -> Action {
        self.skills.retain(|command| !command.is_for(&skill.name));
        self.skill_switched(skill, false)
    }

    /// Takes in that the user switched `skill` on, which they can call by `command` if there is one,
    /// and returns what tells the session.
    pub(crate) fn skill_is_on(
        &mut self,
        skill: OfferedSkill,
        command: Option<SkillCommand>,
    ) -> Action {
        self.skills.retain(|command| !command.is_for(&skill.name));
        self.skills.extend(command);
        self.skill_switched(skill, true)
    }

    fn skill_switched(&mut self, skill: OfferedSkill, is_on: bool) -> Action {
        let switched = SwitchedSkill {
            skill: skill.clone(),
            on: is_on,
        };
        let name = skill.name.clone();
        self.skills_switched
            .insert(name, SessionSkill { skill, is_on });
        Action::Change(SessionChange {
            skills: vec![switched],
            ..SessionChange::default()
        })
    }

    /// What the user said in the session when they were asked whether the web search is on.
    pub(crate) fn search_choice(&self) -> Option<Decision> {
        search_choice(&self.lines)
    }

    /// The lines that this Halter recorded since it opened the session. An earlier one went by
    /// switches of its own.
    fn lines_since_opened(&self) -> &[Line] {
        self.lines.get(self.earlier_lines..).unwrap_or_default()
    }

    /// The words that the user gave tools in the open session, by the name the
    /// model calls each tool by.
    pub(crate) fn words_given(&self) -> BTreeMap<String, ToolWord> {
        let mut words = recorded_tool_words(self.lines_since_opened());
        words.extend(self.tools_given.clone());
        words
    }

    /// Takes in that the user gave these words to tools, by the names the model calls them by, and
    /// returns what tells the session.
    pub(crate) fn give_words(&mut self, tools: BTreeMap<String, ToolWord>) -> Action {
        self.tools_given.extend(tools.clone());
        Action::Change(SessionChange {
            tools,
            ..SessionChange::default()
        })
    }

    /// Takes in the hosts that the session's policy lets commands reach, which the user has
    /// changed, since later questions say what a command can reach.
    pub(crate) fn policy_hosts_are(&mut self, hosts: Vec<String>) {
        if let Some(boundary) = &mut self.boundary {
            boundary.allowed_hosts = hosts;
        }
    }

    /// Gives the text of a note that could not be kept to the writing area, where the user can
    /// put it right, and says `why` in a sentence.
    pub(crate) fn not_kept(&mut self, text: &str, why: &str) {
        self.page = None;
        self.set_text(&format!("/remember {text}"));
        self.note = Some(why.to_owned());
    }

    /// Takes a key while the rewind page is shown.
    fn key_in_rewind(&mut self, code: KeyCode) -> Option<Action> {
        let Some(Page::Rewind(page)) = &mut self.page else {
            return None;
        };
        let previewed = page.goes_back();
        let asked = page.take_key(code);
        if page.goes_back() != previewed {
            self.page_top = 0;
        }
        match asked {
            Asked::Nothing => None,
            Asked::Scroll => {
                self.key_in_page(code, false);
                None
            }
            Asked::Close => {
                self.page = None;
                None
            }
            Asked::Preview(to) => Some(Action::PreviewRewind(to)),
            Asked::Differences(to) => Some(Action::ReadDifferences(to)),
            Asked::Rewind(to) => Some(self.rewind_to(to)),
        }
    }

    /// Takes a key while the writing area is there, or one that does the same without it.
    /// `quit_armed` and `stop_armed` say whether the key before asked for this one to quit or
    /// to stop the prompt.
    fn key_in_writing(
        &mut self,
        key: KeyEvent,
        quit_armed: bool,
        stop_armed: bool,
    ) -> Option<Action> {
        if self.key_in_file_list(key) {
            return None;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let text = self.text();
        let typed_command = self.is_typed_command(&text);
        let choices = slash_command::choices(&text, &self.skills);
        let new_line = key
            .modifiers
            .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc if typed_command => {
                self.clear_writing();
                None
            }
            KeyCode::Enter if typed_command && !new_line => {
                // Only a skill takes more than one line.
                if slash_command::calls_a_skill(&text, &self.skills) && self.line_goes_on() {
                    return None;
                }
                self.run_typed(&text, &choices)
            }
            KeyCode::Tab if typed_command => self.complete(&text, &choices),
            KeyCode::Tab => self.choose_a_row(),
            KeyCode::Up if !choices.is_empty() => {
                self.chosen = self.chosen(&choices).saturating_sub(1);
                None
            }
            KeyCode::Down if !choices.is_empty() => {
                // Kept within the list when read, as the list may shrink before then.
                self.chosen = self.chosen(&choices) + 1;
                None
            }
            KeyCode::Char('?') if text.is_empty() => {
                self.open_page(Page::Keys);
                None
            }
            KeyCode::Esc => self.escape(stop_armed),
            KeyCode::Char('c') if control => self.control_c(quit_armed),
            KeyCode::Char('d') if control && self.writing.is_empty() => self.quit(),
            KeyCode::Char('d') if control => None,
            KeyCode::Char('t') if control => {
                self.screen_action = Some(ScreenAction::Pager);
                None
            }
            KeyCode::Char('y') if control => self.copy_latest_reply(),
            KeyCode::Char('v') if control => self.paste_picture(),
            KeyCode::Char('s') if control => self.open_newest(),
            KeyCode::Char('o') if control => {
                self.change_view(self.view.next());
                None
            }
            KeyCode::Char('l') if control => {
                self.screen_action = Some(ScreenAction::Redraw);
                None
            }
            KeyCode::Char('g') if control => {
                self.screen_action = Some(ScreenAction::Editor(self.text()));
                None
            }
            KeyCode::Char('j') if control => {
                self.writing.insert_newline();
                None
            }
            KeyCode::Enter => self.enter(key.modifiers),
            KeyCode::Up
                if key.modifiers.is_empty() && self.on_first_row() && !self.sent.is_empty() =>
            {
                self.recall_earlier();
                None
            }
            KeyCode::Down
                if key.modifiers.is_empty() && self.on_last_row() && self.recall.is_some() =>
            {
                self.recall_later();
                None
            }
            KeyCode::PageUp => {
                self.scroll_up(self.scroll_page());
                None
            }
            KeyCode::PageDown => {
                self.scroll_down(self.scroll_page());
                None
            }
            // End goes back to the newest line when scrolled up, and else to the end of the
            // line being written.
            KeyCode::End if self.scrolled_to.is_some() => {
                self.follow_the_newest();
                None
            }
            _ => {
                if self.writing.input(key) {
                    // Changed text is the user's own now, so Up and Down start afresh, and the
                    // command list starts again from its top row.
                    self.recall = None;
                    self.chosen = 0;
                    self.name_typed();
                } else {
                    self.naming_at = None;
                }
                None
            }
        }
    }

    /// Shows the `question` about a call of the latest reply, from the gate or about what the
    /// sandbox kept it from, in the session `record`. An open page closes, since it would hide the
    /// question that now takes the keys.
    fn ask(&mut self, record: &[Line], call_id: &str, question: &Question) {
        let call = self.calls.iter().find(|call| call.id == call_id);
        let command = call.map_or_else(String::new, |call| match (question, &call.command) {
            // Another tool may have an argument that is called `command` too.
            (
                Question::Command { .. }
                | Question::Keys { .. }
                | Question::Hosts { .. }
                | Question::Folder { .. },
                Some(command),
            ) => command.clone(),
            _ => call.input.clone(),
        });
        let boundary = self.boundary.clone().map(|mut boundary| {
            // An older record names no setting, and none of those had a mode that opened anything.
            let when_asked = boundary.when_asked.unwrap_or(WhenAsked::Ask);
            boundary
                .allowed_hosts
                .extend(recorded_allowed_hosts(record, when_asked));
            boundary
                .writable
                .extend(recorded_open_folders(record, when_asked));
            boundary
        });
        let job_ports = call.and_then(|call| {
            let input = serde_json::from_str(&call.input).ok()?;
            ports_of_a_start(&call.name, &input)
        });
        let asked = GateQuestion::new(
            call_id,
            question,
            &command,
            job_ports.as_deref(),
            boundary.as_ref(),
        );
        self.question = Some(if running_jobs(record).is_empty() {
            asked
        } else {
            asked.while_jobs_run()
        });
        self.page = None;
        self.chosen_row = None;
        self.drop_key_picker();
        if self.waits_for_the_user(record, question) {
            self.ring();
        }
    }

    /// Takes in what the reviewer said about the open question. The user has the question now if
    /// it gave no answer, unless they answered first or stopped the prompt.
    fn question_reviewed(&mut self, answer: ReviewAnswer) {
        match answer {
            ReviewAnswer::None {
                reason: NoAnswerReason::Dropped,
            }
            | ReviewAnswer::Allow
            | ReviewAnswer::Deny => {}
            ReviewAnswer::None {
                reason:
                    NoAnswerReason::TimedOut
                    | NoAnswerReason::ModelFailed
                    | NoAnswerReason::NotAnAnswer
                    | NoAnswerReason::QuoteNotFound
                    | NoAnswerReason::QuoteUsedBefore,
            } => self.ring(),
        }
    }

    /// Takes a key pressed at `now`. Until the gate's question has been on the screen a moment,
    /// every key is dropped, so a key meant for the text being written can't answer it. The keys
    /// that settle a cut-off prompt wait the same way, and so does the send key after a rewind.
    pub(crate) fn take_key_at(&mut self, key: KeyEvent, now: Timestamp) -> Option<Action> {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let ends = !control && matches!(key.code, KeyCode::Char('s' | 'S'));
        let rewinds = !control && matches!(key.code, KeyCode::Char('r' | 'R'));
        if let (None, Some(Page::Rewind(page))) = (&self.question, &mut self.page)
            && !control
            && !page.takes_key_at(key.code, now)
        {
            return None;
        }
        if let (None, Some(Page::Notes(page))) = (&self.question, &mut self.page)
            && !control
            && !page.takes_key_at(key.code, now)
        {
            return None;
        }
        if let (None, Some(Page::Models(page))) = (&self.question, &self.page)
            && !control
            && !page.takes_key_at(key.code, now)
        {
            return None;
        }
        if let (None, Some(Page::Switch(page))) = (&self.question, &self.page)
            && !control
            && !page.takes_key_at(key.code, now)
        {
            return None;
        }
        if let (None, Some(Page::Settings(page))) = (&self.question, &mut self.page)
            && !control
            && !page.takes_key_at(key.code, now)
        {
            return None;
        }
        if let (None, Some(Page::Closing(page))) = (&self.question, &mut self.page) {
            let takes = if control {
                page.takes_control_key_at(now)
            } else {
                page.takes_keys_at(now)
            };
            if !takes {
                return None;
            }
        }
        if let (None, None, None, Some(after)) = (
            &self.question,
            &self.page,
            &self.cut_off,
            &mut self.after_rewind,
        ) {
            if key.code == KeyCode::Enter
                && !settled(after.shown_at, SETTLE_AFTER_THE_SAME_KEY, now)
            {
                // A key that is held down never settles.
                after.shown_at = None;
                return None;
            }
            self.after_rewind = None;
        }
        let early = match (&self.question, &self.cut_off) {
            (Some(question), _) => !question.takes_keys_at(now),
            (None, Some(cut_off)) => {
                self.page.is_none()
                    && (ends || rewinds || key.code == KeyCode::Enter)
                    && !cut_off.takes_key_at(key.code, now)
            }
            (None, None) => false,
        };
        if !early {
            return self.take_key(key);
        }
        if let Some(cut_off) = &mut self.cut_off {
            // A key that is held down, or a word with two of the letter, never settles.
            cut_off.shown_at = None;
            if key.code == KeyCode::Enter {
                cut_off.stop_armed = false;
            }
        }
        None
    }

    /// Shows the newest lines, wherever the user had scrolled to.
    fn follow_the_newest(&mut self) {
        self.keep_step_in_sight = None;
        self.scrolled_to = None;
        self.keep_at_top = None;
    }

    /// Takes a key while a cut-off prompt waits: the send key carries it on, up to the question
    /// it was waiting on, a second `s` in a row, which `ends_armed` says this would be, ends
    /// it, and `r` shows the places to rewind to. Nothing can be written before the choice, so
    /// any other key is most likely text meant for the writing area: it does nothing, and the
    /// bar's own keys have to settle again after it.
    fn key_in_cut_off_bar(
        &mut self,
        code: KeyCode,
        control: bool,
        ends_armed: bool,
    ) -> Option<Action> {
        if let Some(replaced_by) = self.gives_way_to() {
            self.note = Some(replaced_by.under_way().to_owned());
            return None;
        }
        if code == KeyCode::Enter && self.may_not_be_sent() {
            return None;
        }
        let cut_off = self.cut_off.as_mut()?;
        let action = match code {
            KeyCode::Enter => Action::CarryOn,
            KeyCode::Char('s' | 'S') if !control && ends_armed => Action::Cancel,
            KeyCode::Char('r' | 'R') if !control => {
                self.open_rewind();
                return None;
            }
            KeyCode::Char('s' | 'S') if !control => {
                cut_off.stop_armed = true;
                cut_off.shown_at = None;
                return None;
            }
            _ => {
                cut_off.shown_at = None;
                return None;
            }
        };
        let cut_off = self.cut_off.take()?;
        self.follow_the_newest();
        // The prompt counts as running from now, so the next key acts on it before the
        // session's first line comes back.
        self.activity = Activity::Working;
        if action == Action::CarryOn
            && let Some((call_id, question)) = cut_off.question
        {
            let lines = std::mem::take(&mut self.lines);
            self.ask(&lines, &call_id, &question);
            self.lines = lines;
        }
        Some(action)
    }

    /// Answers the question about a copy with a yes that also opens its folder to commands, once all of
    /// the question has been shown and when the folder can be opened.
    fn copy_and_open(&mut self) -> Option<Action> {
        let question = self
            .question
            .take_if(|question| question.seen_all && question.opens.is_some())?;
        Some(Action::CopyAndOpen {
            call_id: question.call_id,
            folder: question.opens?,
        })
    }

    /// Takes a key while the gate's question is open: `y`, once the whole command has been shown,
    /// and `n` answer it, and so does `s` where a copy's folder can be opened. `v` shows the script files the command runs, Up and Down scroll a
    /// long command, Esc twice and Ctrl+C stop the prompt, which refuses the call, and every
    /// other key does nothing. Enter does nothing, so a stray Enter can't approve. The text
    /// being written is kept for after the question.
    fn key_in_question(&mut self, key: KeyEvent) -> Option<Action> {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let stop_armed = std::mem::take(&mut self.stop_armed);
        let decision = match key.code {
            KeyCode::Char('y' | 'Y')
                if !control && self.question.as_ref().is_some_and(|q| q.seen_all) =>
            {
                Decision::Allowed
            }
            KeyCode::Char('n' | 'N') if !control => Decision::Refused,
            KeyCode::Char('s' | 'S') if !control => return self.copy_and_open(),
            KeyCode::Char('v' | 'V') if !control => {
                if let Some(question) = &self.question
                    && !question.files.is_empty()
                {
                    self.screen_action = Some(ScreenAction::ReadScripts(question.files.clone()));
                }
                return None;
            }
            KeyCode::Esc => return self.escape(stop_armed),
            KeyCode::Char('c') if control => return Some(Action::Cancel),
            KeyCode::Up => {
                if let Some(question) = &mut self.question {
                    question.command_top = question.command_top.saturating_sub(1);
                }
                return None;
            }
            KeyCode::Down => {
                if let Some(question) = &mut self.question {
                    question.command_top += 1;
                }
                return None;
            }
            _ => return None,
        };
        let question = self.question.take()?;
        // Only a key pressed under the question's own words speaks for new sessions. Stopping the
        // prompt refuses the call too, and says nothing about the search.
        if question.asking == Asking::Search {
            let choice = PolicyChange::Search(decision == Decision::Allowed);
            self.screen_action = Some(ScreenAction::KeepAnswer(choice));
        }
        Some(Action::Decide {
            call_id: question.call_id,
            decision,
        })
    }

    /// Takes a key while a page is shown: Esc, Enter, q and ? close it, the arrows and the
    /// page keys scroll it, Ctrl+C and Ctrl+D close it and then do what they always do, and
    /// other keys do nothing. Says whether the key goes on to the usual handling.
    fn key_in_page(&mut self, code: KeyCode, control: bool) -> bool {
        match code {
            KeyCode::Char('c' | 'd') if control => {
                self.page = None;
                self.key_test = None;
                self.key_picker = None;
                self.hub.stop_asking();
                return true;
            }
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | '?') => {
                self.page = None;
            }
            KeyCode::Up => self.page_top = self.page_top.saturating_sub(1),
            KeyCode::Down => self.page_top += 1,
            KeyCode::PageUp => {
                self.page_top = self.page_top.saturating_sub(PAGE_ROWS);
            }
            KeyCode::PageDown => self.page_top += PAGE_ROWS,
            KeyCode::Char('y') if control && self.page == Some(Page::Status) => {
                self.screen_action = Some(ScreenAction::CopyMeterCommand);
                self.note = Some("Sent the halter meter command to the clipboard.".to_owned());
            }
            _ => {}
        }
        false
    }

    fn drop_key_picker(&mut self) {
        if self.key_picker.take().is_some() {
            self.key_test = None;
        }
    }

    /// Shows a page from its top.
    fn open_page(&mut self, page: Page) {
        self.drop_key_picker();
        self.page = Some(page);
        self.page_top = 0;
    }

    /// The command list's chosen row, kept within the rows it has now.
    fn chosen(&self, choices: &[Choice]) -> usize {
        self.chosen.min(choices.len().saturating_sub(1))
    }

    /// Whether the text being written is a command, which Enter runs on the screen.
    pub(crate) fn typing_command(&self) -> bool {
        slash_command::is_command(&self.text())
    }

    /// The rows of the command list for what is written, and which one is chosen.
    pub(crate) fn command_list(&self) -> (Vec<Choice>, usize) {
        let choices = slash_command::choices(&self.text(), &self.skills);
        let chosen = self.chosen(&choices);
        (choices, chosen)
    }

    /// Tab on a command: writes out the chosen row of the list, so the next Tab or Enter
    /// takes it from there. With no row listed, nothing changes.
    fn complete(&mut self, text: &str, choices: &[Choice]) -> Option<Action> {
        // A command with nothing to offer stays as it is, rather than taking Tab as spaces.
        if let Some(choice) = choices.get(self.chosen(choices)) {
            self.set_text(&slash_command::completed(text, choice));
            self.chosen = 0;
        }
        None
    }

    /// Enter on a command: the chosen row of the list when there is one, and else the command
    /// as typed. A command that takes a choice puts its name in the writing area so its
    /// choices are listed. A command that can't run stays written, with a note on why.
    fn run_typed(&mut self, text: &str, choices: &[Choice]) -> Option<Action> {
        let command = match choices.get(self.chosen(choices)).map(|choice| &choice.then) {
            Some(Then::Fill(name)) => {
                self.set_text(name);
                return None;
            }
            Some(Then::Run(command)) => command.clone(),
            None => match slash_command::parse(text, &self.skills) {
                Ok(command) => command,
                Err(why) => {
                    self.note = Some(why);
                    return None;
                }
            },
        };
        // Called now, a skill would go to the session that is about to close, and a switch on the
        // settings page would be lost with it.
        if let (SlashCommand::Skill { .. }, Some(replaced_by)) = (&command, self.gives_way_to()) {
            self.note = Some(replaced_by.under_way().to_owned());
            return None;
        }
        if matches!(command, SlashCommand::Skill { .. }) && self.may_not_be_sent() {
            return None;
        }
        let held = self.replaced_by.is_some()
            && matches!(
                command,
                SlashCommand::Settings | SlashCommand::Model(_) | SlashCommand::SetCheck(_)
            );
        let waits = matches!(
            command,
            SlashCommand::New
                | SlashCommand::Resume
                | SlashCommand::Rewind
                | SlashCommand::Diff
                | SlashCommand::Inspect
        );
        if (held || waits)
            && let Some(busy) = self.busy_with()
        {
            self.note = Some(busy.to_owned());
            self.command_held = true;
            return None;
        }
        if !matches!(command, SlashCommand::Skill { .. }) {
            self.clear_writing();
        } else if self.waits_for_files(text) {
            return None;
        }
        self.run_command(command)
    }

    /// Does what a command asks.
    fn run_command(&mut self, command: SlashCommand) -> Option<Action> {
        match command {
            SlashCommand::View(view) => {
                // Kept again, the view on the screen leaves open what the user opened.
                if view != self.view {
                    self.change_view(view);
                }
                self.screen_action = Some(ScreenAction::Remember(Setting::View(view)));
            }
            SlashCommand::Bell(bell) => {
                self.bell = bell;
                self.screen_action = Some(ScreenAction::Remember(Setting::Bell(bell)));
            }
            SlashCommand::StepTitles(titles) => {
                self.step_titles = titles;
                self.screen_action = Some(ScreenAction::Remember(Setting::StepTitles(titles)));
                let lines = std::mem::take(&mut self.lines);
                self.run_parts.read_on(&active_path(&lines), titles);
                self.lines = lines;
                self.arrange_parts();
                return Some(Action::TitleParts(titles));
            }
            SlashCommand::OpenPages(open) => {
                self.open_pages = open;
                self.screen_action = Some(ScreenAction::Remember(Setting::OpenPages(open)));
            }
            SlashCommand::Theme(theme) => {
                self.theme = theme;
                if self.colours() != theme.colours(self.background) {
                    self.note = Some(format!(
                        "Halter will use the {} theme on a terminal with more colours.",
                        theme.name()
                    ));
                }
                self.screen_action = Some(ScreenAction::Remember(Setting::Theme(theme)));
            }
            SlashCommand::Help => self.open_page(Page::Keys),
            SlashCommand::Status => self.open_page(Page::Status),
            SlashCommand::Jobs => self.open_jobs(),
            SlashCommand::Helpers => self.open_helpers(),
            SlashCommand::Rewind => self.open_rewind(),
            SlashCommand::Compact(keep) => self.compact_next(keep),
            SlashCommand::Diff => {
                self.open_page(Page::Changes(Box::default()));
                return Some(Action::ReadChanges);
            }
            SlashCommand::Report => return self.open_report(),
            SlashCommand::Inspect => return self.inspect(),
            SlashCommand::Settings => {
                self.screen_action = Some(ScreenAction::Settings(SettingsAsk::Show));
            }
            SlashCommand::Notes => self.ask_of_notes(NotesAsk::Show),
            SlashCommand::Pages => self.ask_of_pages(PagesAsk::Show),
            SlashCommand::Model(name) => {
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::Show(name)));
            }
            SlashCommand::Remember(text) => self.ask_of_notes(NotesAsk::Remember(text)),
            SlashCommand::ShowCheck => self.show_check(),
            SlashCommand::SetCheck(setting) => return self.set_check(setting),
            SlashCommand::Skill { words, message } => {
                return Some(self.send_message(words, message));
            }
            SlashCommand::New => return self.start_new(),
            SlashCommand::Resume => self.screen_action = Some(ScreenAction::Sessions),
            SlashCommand::Quit => return self.quit(),
        }
        None
    }

    /// Has the session compact its older turns before the next turn, when there are any.
    fn compact_next(&mut self, keep: Option<String>) {
        self.note = Some(if due_when_asked(&self.lines).is_some() {
            let is_told = false;
            self.to_compact = Some(ToCompact { keep, is_told });
            "Halter compacts the older turns before the next turn.".to_owned()
        } else {
            "There is nothing to compact yet, since the newest turns always stay.".to_owned()
        });
    }

    /// Whether the status line says that the send key opens the digest. It does so for the rest of the
    /// prompt with the compaction and until the next one, while nothing is typed.
    pub(crate) fn offers_the_digest(&self) -> bool {
        self.is_compacted
            && !self.just_sent
            && self.writing.is_empty()
            && self.waits_for_an_arrival().is_none()
    }

    /// Whether the model writes notes for the one that takes over, which the user can stop.
    pub(crate) fn waits_for_notes(&self) -> bool {
        self.replaced_by == Some(ReplacedBy::ThisOneOnceNotesAreWritten)
    }

    /// Asks for a new session in this one's place. One with no prompt yet is as good as new,
    /// unless its settings may be old.
    fn start_new(&mut self) -> Option<Action> {
        if self.prompt_count() == 0 && !self.settings_changed {
            self.note = Some("This session is new already: it has no prompt yet.".to_owned());
            return None;
        }
        if self.asks_before_it_stops_jobs(ClosesFor::NewSession) {
            return None;
        }
        self.wait_for(ReplacedBy::NewSession);
        Some(Action::NewSession)
    }

    /// Takes in that the session is to get `addition` or no longer, and returns whether that is a
    /// change.
    pub(crate) fn join(&mut self, addition: Addition, on: bool) -> bool {
        if on {
            self.beside_jobs.opening_again = OpeningAgain::AsksFirst;
            self.joining.insert(addition)
        } else {
            self.joining.remove(&addition)
        }
    }

    /// Allows only local models from now on, or no longer. `held` is why the session takes no prompt
    /// then, if it takes none.
    pub(crate) fn keep_to_local_models(&mut self, on: bool, held: Option<HeldPrompts>) {
        self.keeps_to_local = Some(on);
        self.held = held;
    }

    /// Lets the session take no prompt while `held` says why. The page of models opens for it, unless
    /// the user picked another already.
    pub(crate) fn hold_prompts(&mut self, held: Option<HeldPrompts>) {
        self.held = held;
        if self.picked.is_none() && self.held.is_some() {
            self.screen_action = Some(ScreenAction::Models(ModelsAsk::Show(None)));
        }
    }

    /// Takes in what came of looking again at the session's model. When nothing keeps it from being
    /// used, what the user wanted to send goes to it.
    pub(crate) fn looked_again(&mut self, held: Option<HeldPrompts>) -> Option<Action> {
        self.still_held(held);
        self.note = self.says_held();
        if self.held.is_some() {
            if self.cut_off.is_some() {
                // The bar takes the place of the writing area, where /model would be typed.
                self.screen_action = Some(ScreenAction::Models(ModelsAsk::Show(None)));
            }
            return None;
        }
        self.take_key(KeyEvent::from(KeyCode::Enter))
    }

    /// Takes in why the session takes no prompt as things are now, if it takes none.
    pub(crate) fn still_held(&mut self, held: Option<HeldPrompts>) {
        self.held = held;
    }

    /// Has the session open again once nothing runs, since its model's key or the model itself
    /// came after it looked.
    pub(crate) fn takes_new_key(&mut self) {
        self.has_new_key = true;
        self.beside_jobs.opening_again = OpeningAgain::AsksFirst;
        self.note = Some(ReplacedBy::ThisOneWithItsKey.under_way().to_owned());
    }

    /// Takes in that the session ends, so it is sent nothing more.
    pub(crate) fn session_ends(&mut self) {
        self.leaving = true;
    }

    /// Whether the session takes no prompt, as far as the last look at its model says.
    pub(crate) fn is_held(&self) -> bool {
        self.held.is_some()
    }

    fn says_held(&self) -> Option<String> {
        self.held.as_ref().map(HeldPrompts::note)
    }

    /// Whether the user's file allows only local models in this session, which `began` so.
    pub(crate) fn keeps_to_local(&self, began: bool) -> bool {
        self.keeps_to_local.unwrap_or(began)
    }

    /// Says why nothing can be sent to the session's model, when nothing can, and has that looked at
    /// again, since a local model's server may have started meanwhile.
    fn may_not_be_sent(&mut self) -> bool {
        if self.held.is_none() {
            return false;
        }
        self.note = self.says_held();
        self.screen_action = Some(ScreenAction::Models(ModelsAsk::LookAgain));
        true
    }

    /// Whether the session has read text from a website or an MCP server.
    pub(crate) fn has_outside_text(&self) -> bool {
        has_outside_text(&self.lines)
    }

    /// What the user turned on that the session gets with its next prompt.
    pub(crate) fn joining(&self) -> &BTreeSet<Addition> {
        &self.joining
    }

    /// Asks for the session to be given what the user turned on, or else to go on with the model
    /// they picked, once it is at rest. A session that is being left gets nothing.
    ///
    /// Before that it asks what a rewind would do that the page on the screen offers.
    pub(crate) fn due(&mut self) -> Option<Action> {
        if let Some(Page::Switch(page)) = &mut self.page
            && let Some(to) = page.asks_about()
        {
            return Some(Action::PreviewRewind(to));
        }
        if let Some(asked) = self.asked.pop_front() {
            return Some(asked);
        }
        if let Some(action) = self.due_for_files() {
            return Some(action);
        }
        if self.replaced_by.is_none()
            && !self.leaving
            && let Some(asked) = &mut self.to_compact
            && !std::mem::replace(&mut asked.is_told, true)
        {
            return Some(Action::Compact(asked.keep.clone()));
        }
        if let Some(files) = self.run_parts.files_to_read() {
            return Some(Action::ReadPart(files));
        }
        if let Some(list) = self.run_parts.list_to_read() {
            return Some(Action::ReadList(list));
        }
        let near = self.rows_near_the_window();
        let shows = |seq| {
            let item = item_of(&self.newest_items, seq);
            item.is_some_and(|item| self.items.has_a_row_in(item, &near, self.view))
        };
        if let Some(files) = self.run_parts.step_to_read(shows) {
            return Some(Action::ReadStep(files));
        }
        if self.leaving || !self.can_open_again() {
            return None;
        }
        if self.cut_off.is_none() {
            if !self.joining.is_empty() && self.jobs_let_it_open_again() {
                self.wait_for(ReplacedBy::ThisOneWithMore);
                return Some(Action::GiveMore(self.joining.clone()));
            }
            // The user may just have been asked about the jobs.
            if self.page.is_some() {
                return None;
            }
            if let Some(picked) = self.picked.take() {
                let has_notes = std::mem::take(&mut self.has_notes_for_the_next);
                // Nothing may be sent to a model that is held.
                if !has_notes && self.held.is_none() && picked.compacts(&self.lines).is_some() {
                    self.wait_for(ReplacedBy::ThisOneOnceNotesAreWritten);
                    let change = Box::new(picked.change());
                    self.picked_once_notes_are_written = Some(picked);
                    return Some(Action::WriteNotesFor(change));
                }
                self.wait_for(ReplacedBy::ThisOneWithAnotherModel);
                return Some(Action::ChangeModel(picked));
            }
        }
        if !self.has_new_key || !self.jobs_let_it_open_again() {
            return None;
        }
        self.has_new_key = false;
        self.wait_for(ReplacedBy::ThisOneWithItsKey);
        Some(Action::UseNewKey)
    }

    /// Whether the user is on the conversation and nothing runs. A prompt that was cut off may
    /// still wait for their answer, and that one keeps its model but can get its key.
    fn can_open_again(&self) -> bool {
        self.page.is_none() && self.busy_with().is_none()
    }

    /// What is about to take this session's place, also when it was picked a moment ago and not
    /// asked for yet.
    fn gives_way_to(&self) -> Option<ReplacedBy> {
        let next = if self.picked.is_some() && self.cut_off.is_none() {
            Some(ReplacedBy::ThisOneWithAnotherModel)
        } else {
            let opens = self.has_new_key && self.jobs_running == 0;
            opens.then_some(ReplacedBy::ThisOneWithItsKey)
        };
        self.replaced_by
            .or_else(|| next.filter(|_| self.can_open_again()))
    }

    /// Holds back what would go to this session until `replaced_by` has taken its place.
    fn wait_for(&mut self, replaced_by: ReplacedBy) {
        self.replaced_by = Some(replaced_by);
        self.note = Some(replaced_by.under_way().to_owned());
    }

    /// Says that the session that was asked for could not start, since `why`, and that this one
    /// goes on.
    pub(crate) fn not_replaced(&mut self, why: &str) {
        self.for_new_session = None;
        let failed = match self.replaced_by.take() {
            Some(ReplacedBy::EarlierSession) => {
                "That session could not be opened, so you are still in this one"
            }
            Some(ReplacedBy::NewSession) | None => {
                "The new session could not start, so you are still in this one"
            }
            Some(ReplacedBy::ThisOneWithMore) => {
                self.joining.clear();
                "This session goes on without what you turned on in /settings"
            }
            Some(ReplacedBy::ThisOneWithItsKey) => "This session still can't go on",
            Some(ReplacedBy::ThisOneOnceNotesAreWritten | ReplacedBy::ThisOneWithAnotherModel) => {
                "This session keeps its model"
            }
        };
        self.note = None;
        let said = format!("{failed}: {why}");
        if self.has_conversation() {
            self.notice(said);
            self.follow_the_newest();
        } else {
            // The start screen shows no notices.
            self.start_says = vec![said];
        }
    }

    /// The state for the session that takes this one's place: the look of the screen, the text
    /// being written and the texts sent before stay, and the conversation begins empty.
    pub(crate) fn for_the_next_session(self) -> State {
        // The model is for this session alone, which stays when it is only given more or its key.
        let same_session = matches!(
            self.replaced_by,
            Some(ReplacedBy::ThisOneWithMore | ReplacedBy::ThisOneWithItsKey)
        );
        let same_record =
            same_session || self.replaced_by == Some(ReplacedBy::ThisOneWithAnotherModel);
        let to_compact = self.to_compact.filter(|_| same_record);
        let mut next = State {
            writing: self.writing,
            sent: self.sent,
            long_pastes: self.long_pastes,
            recall: self.recall,
            to_compact: to_compact.map(|asked| ToCompact {
                is_told: false,
                ..asked
            }),
            chosen: self.chosen,
            named: self.named.unread(),
            picked_names: self.picked_names,
            hub: self.hub,
            loading: self.loading,
            arriving: self.arriving,
            arrivals: self.arrivals,
            from_clipboard: self.from_clipboard,
            view: self.view,
            theme: self.theme,
            bell: self.bell,
            step_titles: self.step_titles,
            open_pages: self.open_pages,
            colour_support: self.colour_support,
            background: self.background,
            glyphs: self.glyphs,
            focus: self.focus,
            clicks: self.clicks,
            picked: self
                .picked
                .filter(|_| same_session)
                .or(self.for_new_session),
            // The prompt that was taken back still stands in the writing area.
            after_rewind: self.after_rewind.map(|_| AfterRewind::default()),
            ..State::new()
        };
        next.ask_again_for_arrivals();
        next
    }

    /// Empties the writing area.
    fn clear_writing(&mut self) {
        self.writing = TextArea::default();
        self.recall = None;
        self.chosen = 0;
        self.named = NamedFiles::default();
        self.naming_at = None;
        self.list_closed = None;
        self.arriving.clear();
    }

    /// Takes in a mouse event that came at `now`: a click on a copy icon copies, a drag
    /// selects text and copies it when the button comes up, two presses at one spot copy the
    /// word there and three the row, and the wheel scrolls.
    pub(crate) fn take_mouse(&mut self, mouse: MouseEvent, now: Timestamp) {
        let spot = Spot {
            row: mouse.row,
            column: mouse.column,
        };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => return self.press(spot, now),
            MouseEventKind::Drag(MouseButton::Left) => {
                if self.dragging
                    && let Some(selection) = &mut self.selection
                {
                    selection.head = spot;
                }
                return;
            }
            MouseEventKind::Up(MouseButton::Left) => return self.release(spot, now),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => self.selection = None,
            _ => return,
        }
        if self.page.is_some() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    if let Some(Page::Jobs(page)) = &mut self.page {
                        page.scrolled_up();
                    }
                    self.page_top = self.page_top.saturating_sub(WHEEL_ROWS);
                }
                MouseEventKind::ScrollDown => self.page_top += WHEEL_ROWS,
                _ => {}
            }
            return;
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => self.scroll_up(WHEEL_ROWS),
            MouseEventKind::ScrollDown => self.scroll_down(WHEEL_ROWS),
            _ => {}
        }
    }

    /// A page of scrolling: the rows shown, less two so the reader keeps their place.
    fn scroll_page(&self) -> usize {
        self.last_view.rows.saturating_sub(2).max(1)
    }

    /// Takes in how long the conversation is and how many rows show it, as the screen is about
    /// to draw it. A view scrolled to the newest page or past it, as after the window grew,
    /// follows the newest line again.
    pub(crate) fn set_view(&mut self, view: ConversationView) {
        self.last_view = view;
        let newest_top = self.newest_top();
        self.scrolled_to = self.scrolled_to.filter(|top| *top < newest_top);
    }

    /// Shows another view. A reader scrolled up keeps the item at the top of the screen there,
    /// once the screen has drawn the new view.
    fn change_view(&mut self, view: View) {
        self.view = view;
        self.items.reset_turns();
        self.clicked_headings.clear();
        self.keep_step_in_sight = None;
        self.keep_at_top = self.scrolled_to.map(|top| self.items.item_at(top));
    }

    /// Takes in the screen rows a click copies from, as just drawn.
    pub(crate) fn set_copy_rows(&mut self, copy_rows: Vec<CopyRow>) {
        self.copy_rows = copy_rows;
    }

    /// A left press at `spot` at `now`: on a copy icon it copies, and elsewhere it starts a
    /// selection, or picks the word or the row when it is the second or third in quick turn.
    fn press(&mut self, spot: Spot, now: Timestamp) {
        let below = self.heading_at(spot.row);
        let heading = below.map(|heading| heading.opens);
        let arrow = below.is_some_and(|heading| heading.column == spot.column);
        let presses = match self.last_press {
            Some((at, then, presses, earlier))
                if !arrow
                    && at == spot
                    && heading == earlier
                    && now.duration_since(then) <= QUICK_TURN
                    && then <= now =>
            {
                presses % 3 + 1
            }
            _ => 1,
        };
        self.last_press = Some((spot, now, presses, heading));
        // A second press at the same word selects it instead of opening what stands there.
        if (arrow || presses > 1)
            && let Some(heading) = heading
        {
            self.clicked_headings
                .retain(|(clicked, _)| *clicked != heading);
        }
        self.clicked_picture = None;
        self.dragging = false;
        self.selection = None;
        if self.click(spot.column, spot.row) {
            return;
        }
        match presses {
            1 => {
                self.selection = Some(Selection {
                    anchor: spot,
                    head: spot,
                });
                self.dragging = true;
            }
            2 => {
                self.selection = self.screen_text.word_at(spot);
                self.copy_selection();
            }
            _ => {
                self.selection = self.screen_text.row_at(spot);
                self.copy_selection();
            }
        }
    }

    /// The left button came up: a drag that moved copies what it selected, and a press that
    /// didn't move selects nothing.
    fn release(&mut self, spot: Spot, now: Timestamp) {
        if !std::mem::take(&mut self.dragging) {
            return;
        }
        match self.selection {
            Some(selection) if selection.anchor != selection.head => self.copy_selection(),
            Some(selection) => {
                self.selection = None;
                if selection.anchor == spot {
                    self.click_at(spot, now);
                }
            }
            None => {}
        }
    }

    /// Sends the selected text to the clipboard. A selection of only spaces is dropped.
    fn copy_selection(&mut self) {
        let Some(selection) = self.selection else {
            return;
        };
        let text = self.screen_text.selected(selection);
        if text.trim().is_empty() {
            self.selection = None;
            return;
        }
        self.note = Some("Sent the selection to the clipboard.".to_owned());
        self.screen_action = Some(ScreenAction::Copy(text));
    }

    /// Takes in the screen's text as just drawn, which a selection is read from. A selection
    /// whose text moved, as when new output scrolls the conversation or the window changes
    /// size, is dropped, so it never copies or shows other text than was selected.
    pub(crate) fn set_screen_text(&mut self, screen_text: ScreenText) {
        let layout = (self.top_line(), screen_text.size());
        if self.selection.is_some() && self.selection_layout != Some(layout) {
            self.selection = None;
            self.dragging = false;
        }
        self.selection_layout = Some(layout);
        self.screen_text = screen_text;
    }

    /// A left click on a copy icon, or a column beside it, sends its text to the clipboard,
    /// as does one anywhere on a row whose whole width copies. Says whether it hit one.
    fn click(&mut self, column: u16, row: u16) -> bool {
        let hit = |copy: &&CopyRow| {
            copy.row == row && copy.column.is_none_or(|icon| column.abs_diff(icon) <= 1)
        };
        let Some(copy) = self.copy_rows.iter().find(hit) else {
            return false;
        };
        self.note = Some(format!("Sent {} to the clipboard.", copy.what));
        self.screen_action = Some(ScreenAction::Copy(copy.text.clone()));
        true
    }

    /// Lays out the conversation for a window that shows `rows` rows of it, and returns those. `now`
    /// times a model call that has sent nothing back yet and the steps that run. The work does not grow
    /// with the conversation, except in the first frame, after a rewind and when `look` is another one
    /// than in the last frame.
    pub(crate) fn conversation_in_sight(
        &mut self,
        rows: usize,
        now: Timestamp,
        look: &ItemLook,
    ) -> RowsInSight {
        let lines = self.items.lay_out(self.activity, now, look);
        if let Some(item) = self.keep_at_top.take() {
            self.scrolled_to = self.items.first_row(item).or(self.scrolled_to);
        }
        if let Some((item, offset)) = self.keep_step_in_sight.take()
            && let (Some(first), Some(last)) =
                (self.items.first_row(item), self.items.last_row(item))
        {
            // If this step closed, the detail row may be gone, but its status row is still there.
            self.scrolled_to = Some(first.saturating_add_signed(offset).min(last));
        }
        self.set_view(ConversationView { lines, rows });
        let top = self.top_line();
        self.items
            .rows_in_sight(top, rows, self.activity, now, look)
    }

    /// The first line the screen shows: where the user scrolled to, or the start of the newest
    /// page.
    pub(crate) fn top_line(&self) -> usize {
        self.scrolled_to.unwrap_or_else(|| self.newest_top())
    }

    /// The rows that the window shows, and as many above and below it, which a page up or down brings.
    fn rows_near_the_window(&self) -> Range<usize> {
        let (top, rows) = (self.top_line(), self.last_view.rows);
        top.saturating_sub(rows)..top + 2 * rows
    }

    /// Keeps the row at the top of the window there for a reader who scrolled up, whatever changes above
    /// it before the next frame.
    fn keep_the_top_row(&mut self) {
        if self.scrolled_to.is_some() && self.keep_step_in_sight.is_none() {
            self.keep_step_in_sight = Some(self.item_at_the_top());
        }
    }

    /// The item that the row at the top of the window belongs to, and how far below its first row that is.
    fn item_at_the_top(&self) -> (usize, isize) {
        let top = self.top_line();
        let item = self.items.containing_row(top);
        let below = self.items.first_row(item).map_or(0, |first| {
            top.cast_signed().saturating_sub(first.cast_signed())
        });
        (item, below)
    }

    /// The first line shown when following the newest line.
    fn newest_top(&self) -> usize {
        self.last_view.lines.saturating_sub(self.last_view.rows)
    }

    fn scroll_up(&mut self, rows: usize) {
        self.scroll_to(self.top_line().saturating_sub(rows));
    }

    fn scroll_down(&mut self, rows: usize) {
        self.scroll_to(self.top_line().saturating_add(rows));
    }

    fn scroll_to(&mut self, top: usize) {
        let newest = self.newest_top();
        let top = top.min(newest);
        if top == self.top_line() {
            return;
        }
        self.keep_step_in_sight = None;
        self.keep_at_top = None;
        self.scrolled_to = (top < newest).then_some(top);
    }

    /// Takes in pasted text as it is, line breaks included.
    pub(crate) fn take_paste(&mut self, text: &str) {
        // Pasted text could hold a `y`, so it never reaches an open question, and there is no
        // writing area while a cut-off prompt waits.
        if let Some(cut_off) = &mut self.cut_off {
            cut_off.shown_at = None;
            cut_off.stop_armed = false;
            return;
        }
        if self.question.is_some() {
            return;
        }
        if let Some(Page::Settings(page)) = &mut self.page {
            page.take_paste(text);
            return;
        }
        if let Some(Page::Models(page)) = &mut self.page {
            page.take_paste(text);
            return;
        }
        if let Some(Page::Pages(page)) = &mut self.page {
            page.take_paste(text);
            return;
        }
        self.chosen_row = None;
        self.command_held = false;
        if std::mem::take(&mut self.send_held) {
            // It said that the message goes by itself.
            self.note = None;
        }
        self.naming_at = None;
        self.recall = None;
        self.chosen = 0;
        self.paste(&text.replace("\r\n", "\n").replace('\r', "\n"));
    }

    /// Ctrl+C stops a running prompt, else clears the text, else asks for a second press to
    /// quit.
    fn control_c(&mut self, quit_armed: bool) -> Option<Action> {
        if self.runs() {
            return Some(Action::Cancel);
        }
        if !self.writing.is_empty() {
            self.clear_writing();
            return None;
        }
        if quit_armed {
            return self.quit();
        }
        self.quit_armed = true;
        None
    }

    /// Takes in the screen rows of the pictures, as just drawn.
    pub(crate) fn set_picture_rows(&mut self, picture_rows: Vec<PictureRow>) {
        self.picture_rows = picture_rows;
    }

    /// Takes in the screen rows where a click opens something.
    pub(crate) fn set_heading_rows(&mut self, rows: Vec<HeadingRow>) {
        if self.dragging
            && let Some((spot, _, _, pressed)) = self.last_press
            && pressed
                != rows
                    .iter()
                    .find(|heading| heading.row == spot.row)
                    .map(|heading| heading.opens)
        {
            // A reflow may have put a different step underneath the pointer since mouse-down.
            self.dragging = false;
            self.selection = None;
            self.last_press = None;
        }
        self.heading_rows = rows;
    }

    /// Removes targets when the conversation is hidden for a page or rewind.
    pub(crate) fn hide_heading_rows(&mut self) {
        self.set_heading_rows(Vec::new());
        self.clicked_headings.clear();
    }

    fn heading_at(&self, row: u16) -> Option<HeadingRow> {
        let mut headings = self.heading_rows.iter();
        headings.find(|heading| heading.row == row).copied()
    }

    /// The disclosure arrow acts immediately. Clicking the heading waits to see if the user
    /// wants to select a word. On a picture step, the rest of the row still opens the viewer.
    fn click_at(&mut self, spot: Spot, now: Timestamp) {
        let heading = self.heading_at(spot.row);
        if let Some(heading) = heading.filter(|heading| heading.column == spot.column) {
            self.turn(heading.opens);
            return;
        }
        if self.has_viewer
            && let Some(shown) = self.picture_rows.iter().find(|shown| shown.row == spot.row)
        {
            self.clicked_picture = Some((shown.picture.clone(), now));
        } else if let Some(heading) = heading {
            self.clicked_headings.push_back((heading.opens, now));
        }
    }

    /// Opens or closes what `heading` stands over, and keeps the heading where it is on the screen.
    fn turn(&mut self, heading: Heading) {
        let item = heading.item();
        let (Some(row), Some(first)) = (self.items.row_of(heading), self.items.first_row(item))
        else {
            return;
        };
        let top = self.top_line();
        let at_the_top = self.item_at_the_top();
        let detail = self.items.turn(heading, self.view);
        // A deferred click still opens it if the reader scrolls away first.
        // Do not pull the window back to it, or shift the text the reader just scrolled to.
        if row < top {
            if self.scrolled_to.is_some() && self.keep_step_in_sight.is_none() {
                self.keep_step_in_sight = Some(at_the_top);
            }
            return;
        }
        let offset = row - top;
        if offset >= self.last_view.rows {
            return;
        }
        let offset = if detail == Detail::Open {
            // Leave at least one row of detail on screen even when opening the last one.
            offset.min(self.last_view.rows.saturating_sub(3))
        } else {
            offset
        };
        let below_first = (row - first).cast_signed();
        self.keep_step_in_sight = Some((item, below_first - offset.cast_signed()));
    }

    /// Takes in what time has passed and handles a single click after its selection window.
    pub(crate) fn time_passed(&mut self, now: Timestamp) -> bool {
        self.now = now;
        let is_over = |then: Timestamp| now.duration_since(then) > QUICK_TURN || now < then;
        let mut changed = false;
        while self
            .clicked_headings
            .front()
            .is_some_and(|(_, then)| is_over(*then))
        {
            if let Some((heading, _)) = self.clicked_headings.pop_front() {
                self.turn(heading);
                changed = true;
            }
        }
        let Some((picture, _)) = self.clicked_picture.take_if(|(_, then)| is_over(*then)) else {
            return changed;
        };
        let picture = ToOpen::Picture(picture);
        self.note = Some(picture.opening().to_owned());
        self.asked.push_back(Action::Open(picture));
        true
    }

    fn open_newest(&mut self) -> Option<Action> {
        let newest = self.items.iter().rev().find_map(newest_to_open);
        let said = newest.as_ref().map_or(
            "There is no picture and no page to open yet.",
            ToOpen::opening,
        );
        self.note = Some(said.to_owned());
        newest.map(Action::Open)
    }

    /// Takes in what the user is told of something that was not opened.
    pub(crate) fn not_opened(&mut self, why: String) {
        self.note = None;
        if self.tell_on_pages("It didn't open", &why) {
            return;
        }
        // The conversation keeps all of it, which one row under another page may not show.
        if self.page.is_some() {
            self.note = Some(why.clone());
        }
        self.notice(why);
        self.follow_the_newest();
    }

    /// Asks the screen to copy Halter's latest reply, when there is one.
    fn copy_latest_reply(&mut self) -> Option<Action> {
        let latest = self.items.iter().rev().find_map(|item| {
            if let Item::Reply { text } = item {
                Some(text.clone())
            } else {
                None
            }
        });
        if let Some(text) = latest {
            self.screen_action = Some(ScreenAction::Copy(text));
            self.note = Some("Sent the latest reply to the clipboard.".to_owned());
        }
        None
    }

    /// Esc while Halter works asks for a second press, and the second press stops it. Esc at
    /// any other time does nothing.
    fn escape(&mut self, stop_armed: bool) -> Option<Action> {
        if !self.runs() {
            return None;
        }
        if stop_armed {
            return Some(Action::Cancel);
        }
        self.stop_armed = true;
        None
    }

    /// Enter sends, unless Shift or Alt is held or the text ends in a backslash before the
    /// cursor, which all start a new line instead: Ctrl+J is the one new-line key every
    /// terminal sends, and these are the ones people try first.
    fn enter(&mut self, modifiers: KeyModifiers) -> Option<Action> {
        if modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) {
            self.writing.insert_newline();
            return None;
        }
        if self.line_goes_on() {
            return None;
        }
        if self.writing.is_empty() && self.waits_for_an_arrival().is_none() {
            // The first press may have sent something, and the second meant the same.
            if !self.just_sent {
                self.screen_action = read_in_place(&self.lines).map(ScreenAction::ReadText);
            }
            return None;
        }
        self.send()
    }

    /// Starts a new line when a backslash stands before the cursor, which it takes away, and says
    /// whether it did.
    fn line_goes_on(&mut self) -> bool {
        let DataCursor(row, column) = self.writing.cursor();
        let before_cursor = column
            .checked_sub(1)
            .and_then(|before| self.writing.lines()[row].chars().nth(before));
        let goes_on = before_cursor == Some('\\');
        if goes_on {
            self.writing.delete_char();
            self.writing.insert_newline();
        }
        goes_on
    }

    /// The text being written, its lines joined.
    fn text(&self) -> String {
        self.writing.lines().join("\n")
    }

    /// Puts `text` in the writing area in place of what was there, with the cursor at its end.
    fn set_text(&mut self, text: &str) {
        self.writing = TextArea::new(text.split('\n').map(str::to_owned).collect());
        self.naming_at = None;
        self.chosen = 0;
        self.writing.move_cursor(CursorMove::Bottom);
        self.writing.move_cursor(CursorMove::End);
    }

    /// Takes where a copy got to. One that reached no clipboard says so in place of the note
    /// that said it was sent.
    pub(crate) fn take_copied(&mut self, copied: Copied) {
        match copied {
            Copied::ToTheClipboard | Copied::ToTheTerminal => {}
            Copied::Nowhere => self.note = Some(NOT_COPIED.to_owned()),
        }
    }

    /// Takes back the text the user's editor left, in place of what was written.
    pub(crate) fn take_edited(&mut self, text: &str) {
        self.recall = None;
        self.set_text(text);
    }

    fn on_first_row(&self) -> bool {
        self.writing.cursor().0 == 0
    }

    fn on_last_row(&self) -> bool {
        self.writing.cursor().0 + 1 >= self.writing.lines().len()
    }

    /// Up on the first row shows the text sent before the one shown, keeping what was being
    /// written for Down to bring back. The oldest stays when there is none before it.
    fn recall_earlier(&mut self) {
        let draft = self.text();
        let newest = self.sent.len();
        let recall = self.recall.get_or_insert(Recall {
            index: newest,
            draft,
        });
        recall.index = recall.index.saturating_sub(1);
        let text = self.sent[recall.index].clone();
        self.set_text(&text);
        self.read_files_again();
    }

    /// Down on the last row shows the text sent after the one shown, and past the newest, what
    /// was being written before the first Up.
    fn recall_later(&mut self) {
        let Some(recall) = &mut self.recall else {
            return;
        };
        recall.index += 1;
        let text = if let Some(text) = self.sent.get(recall.index) {
            text.clone()
        } else {
            let draft = std::mem::take(&mut recall.draft);
            self.recall = None;
            draft
        };
        self.set_text(&text);
        self.read_files_again();
    }

    /// Enter sends the text: as a prompt when it is the user's turn, and else as a message
    /// that Halter reads after its current step.
    fn send(&mut self) -> Option<Action> {
        let text = self.text();
        if text.trim().is_empty() && self.waits_for_an_arrival().is_none() {
            return None;
        }
        if let Some(replaced_by) = self.gives_way_to() {
            // Sent now, it would go to the session that is about to close.
            self.note = Some(replaced_by.under_way().to_owned());
            return None;
        }
        if self.may_not_be_sent() {
            return None;
        }
        if self.waits_for_files(&text) {
            return None;
        }
        Some(self.send_message(text.clone(), text))
    }

    /// Sends `message` for the `words` the user wrote, which are the same unless they called a
    /// skill.
    fn send_message(&mut self, words: String, message: String) -> Action {
        let files = self.files_for(&words);
        let pasted = self.long_pastes.in_words(&words);
        self.clear_writing();
        let sent = if files.is_empty() && pasted.is_empty() {
            Action::Send(message.clone())
        } else {
            Action::SendWithFiles(message.clone(), files, pasted)
        };
        self.sent.push(words);
        self.just_sent = true;
        self.goes_to_the_session(message);
        sent
    }

    /// Why the session can't take comments from a page now, in a sentence, when it can't. What is on the
    /// screen stays as it is.
    pub(crate) fn keeps_comments_out(&self) -> Option<String> {
        if self.leaving {
            return Some("Halter is closing this session.".to_owned());
        }
        if let Some(replaced_by) = self.gives_way_to() {
            return Some(replaced_by.under_way().to_owned());
        }
        if self.cut_off.is_some() {
            return Some("Halter asks what to do with the prompt that was cut off.".to_owned());
        }
        if self.rewinding.is_some() {
            return Some("Halter is still busy with the last rewind.".to_owned());
        }
        // What the user chooses there needs a session at rest, so no prompt may start under it.
        if matches!(
            self.page,
            Some(Page::Rewind(_) | Page::Switch(_) | Page::Closing(_))
        ) {
            return Some("Halter waits for your answer on its screen.".to_owned());
        }
        self.says_held()
    }

    /// Takes in the comments that the user sent from a page, and gives what sends them as their next
    /// message. What they are typing stays. `keeps_comments_out` says first whether it may.
    pub(crate) fn comments_came(&mut self, comments: &PageComments) -> Action {
        let message = comments.prompt();
        self.goes_to_the_session(message.clone());
        Action::Send(message)
    }

    /// Shows that `message` is on its way to the session.
    fn goes_to_the_session(&mut self, message: String) {
        if self.activity != Activity::Idle {
            self.waiting.push(Waiting {
                text: message,
                files: Vec::new(),
                recorded: false,
            });
        }
        if self.runs() {
            return;
        }
        // A new prompt is what the user wants to watch, wherever they had scrolled to.
        self.follow_the_newest();
        // The prompt counts as running from now, so a quick second Enter or Ctrl+C acts on it
        // before its first line comes back.
        self.activity = Activity::Working;
    }

    fn prompt_recorded(&mut self, at: Timestamp, text: &str, attached: &[MessageFile]) {
        self.message_became_a_prompt(text, attached);
        self.is_compacted = false;
        self.prompt_started = Some(at);
        self.check_said = None;
        self.activity = Activity::Working;
        self.items.push(Item::Prompt {
            text: shown_words(text, attached),
            files: sent_files(attached),
        });
    }

    /// Drops the waiting message a prompt started from: one sent just as the last prompt ended
    /// starts the next one instead.
    fn message_became_a_prompt(&mut self, text: &str, attached: &[MessageFile]) {
        if let Some(index) = self.waiting.iter().position(|message| {
            !message.recorded && is_the_same_message(&message.text, text, attached)
        }) {
            self.waiting.remove(index);
        }
    }

    /// Marks a waiting message as recorded, so the next model call reads it.
    fn message_recorded(&mut self, text: &str, attached: &[MessageFile]) {
        let files = sent_files(attached);
        match self
            .waiting
            .iter_mut()
            .find(|message| !message.recorded && is_the_same_message(&message.text, text, attached))
        {
            Some(message) => {
                message.files = files;
                message.recorded = true;
            }
            // A message this screen did not send, which no screen does today, still shows until
            // Halter reads it.
            None => self.waiting.push(Waiting {
                text: shown_words(text, attached),
                files,
                recorded: true,
            }),
        }
    }

    /// Rings the terminal's bell, unless the user turned it off.
    fn ring(&mut self) {
        match self.bell {
            Bell::On => self.screen_action = Some(ScreenAction::Bell),
            Bell::Off => {}
        }
    }

    /// Whether a `question` just asked in the session `record` waits for the user. A setting can answer it instead, and so can the reviewer.
    fn waits_for_the_user(&self, record: &[Line], question: &Question) -> bool {
        let set = self.boundary.as_ref().and_then(|it| it.when_asked);
        match (question, set) {
            (_, Some(WhenAsked::Bypass)) => false,
            (Question::Hosts { .. } | Question::Folder { .. }, _)
            | (_, None | Some(WhenAsked::Ask))
            | (Question::Keys { .. } | Question::ToolCall { .. }, Some(WhenAsked::Review)) => true,
            (Question::Command { .. }, Some(WhenAsked::Review)) => reviewer_retired(record),
            (_, Some(WhenAsked::Allow | WhenAsked::Refuse | WhenAsked::Wait)) => false,
        }
    }

    /// Ends the prompt with `end`.
    fn end_prompt(&mut self, end: Item) {
        // A prompt that ends early records the messages it did not read just before its last
        // line, so they join the conversation here and not after the next prompt.
        self.place_read_messages();
        self.stop_armed = false;
        self.items.push(end);
        self.model_wait = None;
        self.activity = Activity::Idle;
    }

    /// Moves the messages the session has recorded into the conversation, since the model call
    /// starting now reads them.
    fn place_read_messages(&mut self) {
        let (read, unread): (Vec<Waiting>, Vec<Waiting>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|message| message.recorded);
        self.waiting = unread;
        for message in read {
            self.items.push(Item::Message {
                text: without_called_skill(&message.text).to_owned(),
                files: message.files,
            });
        }
    }

    /// Shows each of `notices`, such as a warning found before the session started.
    pub(crate) fn add_notices(&mut self, notices: Vec<String>) {
        for text in &notices {
            self.notice(text.clone());
        }
        self.opening_notices.extend(notices);
    }

    /// The meter's row for every model call so far.
    pub(crate) fn meter_rows(&self) -> Vec<MeterRow> {
        meter_rows(&self.lines)
    }

    /// How many calls to `tool` the session has made.
    pub(crate) fn web_calls(&self, tool: WebTool) -> usize {
        calls_to(tool, &self.lines)
    }

    /// Opens with the settings kept from earlier sessions, and says what was wrong with them.
    pub(crate) fn use_settings(&mut self, settings: Settings, problem: Option<String>) {
        self.view = settings.view.unwrap_or_default();
        self.bell = settings.bell.unwrap_or_default();
        self.step_titles = settings.step_titles.unwrap_or_default();
        self.open_pages = settings.open_pages.unwrap_or_default();
        self.theme = settings.theme.unwrap_or_default();
        self.note = problem;
    }

    /// The colours the screen is drawn in: the chosen theme, as far as the terminal shows it.
    pub(crate) fn colours(&self) -> Theme {
        self.colour_support.colours(self.theme, self.background)
    }

    /// Whether there is a conversation to show: a prompt, or what a rewind to the first one did.
    pub(crate) fn has_conversation(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, Item::Prompt { .. } | Item::Rewound { .. }))
    }

    /// How many prompts the session has started, those of the branches it left too.
    pub(crate) fn prompt_count(&self) -> usize {
        self.lines
            .iter()
            .filter(|line| matches!(line.entry, Entry::PromptStarted { .. }))
            .count()
    }
}

/// `receipt` without the folders in Halter's `home` where commands can always write, since those say
/// nothing about this rewind. The folder for pages is there only when something went into it.
fn without_own_folders(receipt: &Receipt, home: Option<&Path>) -> Receipt {
    let mut receipt = receipt.clone();
    if let Some(home) = home {
        let folders = &mut receipt.not_tracked.outside_folders;
        let pages = home.join("pages");
        folders.retain(|folder| {
            let folder = Path::new(folder);
            !folder.starts_with(home) || folder.starts_with(&pages)
        });
    }
    receipt
}

/// The text blocks of a reply, joined. Tool calls show as their own steps.
fn reply_text(blocks: &[Block]) -> String {
    let texts: Vec<&str> = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            Block::ToolCall { .. } | Block::MalformedToolCall { .. } => None,
        })
        .collect();
    texts.join("\n\n").trim().to_owned()
}

/// The tool calls of a reply, with their inputs on one line.
fn calls(blocks: &[Block]) -> Vec<Call> {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { .. } => None,
            Block::ToolCall { id, name, input } => Some(Call {
                id: id.clone(),
                name: name.clone(),
                input: input.to_string(),
                command: input["command"].as_str().map(str::to_owned),
                path: named_file(input),
            }),
            Block::MalformedToolCall {
                id,
                name,
                arguments,
                ..
            } => Some(Call {
                id: id.clone(),
                name: name.clone(),
                input: arguments.replace('\n', " "),
                command: None,
                path: None,
            }),
        })
        .collect()
}

/// What a guard's notice says it did.
fn guard_words(guard: Guard) -> String {
    match guard {
        Guard::FinishCheck => "Asked the model to check its work before it finishes.".to_owned(),
        Guard::CheckSet => "Told the model of the check and of its first run.".to_owned(),
        Guard::Check => "Sent the output of the check back to the model.".to_owned(),
        Guard::RunningJobs => "Told the model that a job is still running.".to_owned(),
        Guard::Inspection => {
            "Sent the faults that the inspection showed back to the model.".to_owned()
        }
        Guard::CutOffReply => {
            "The reply was cut off at the output limit. Asked the model to go on.".to_owned()
        }
        Guard::EmptyReply => "The reply was empty. Asked the model to go on.".to_owned(),
        Guard::TypedCall => {
            "The reply held a tool call written as text, so nothing ran. Asked the model to make \
             the call."
                .to_owned()
        }
    }
}

/// The item that the line `seq` brought, among the `newest` ones of each line.
fn item_of(newest: &[(u64, usize)], seq: u64) -> Option<usize> {
    let found = newest.binary_search_by_key(&seq, |(line, _)| *line);
    found.ok().map(|at| newest[at].1)
}

/// What a snapshot that could not be taken says: why, and what is missing without it.
fn failed_checkpoint_words(failure: &CheckpointFailure) -> String {
    let why = crate::text_log::shown(&failure.to_string());
    format!("No checkpoint was taken: {why}.")
}

/// What `entry` says in one notice that needs nothing but the line itself, or none when it shows in
/// another way.
fn notice_words(entry: &Entry) -> Option<String> {
    match entry {
        Entry::ContextCleared { results, .. } => Some(cleared_words(*results)),
        Entry::PicturesCleared { pictures, .. } => Some(cleared_pictures_words(*pictures)),
        Entry::PicturesMissing { files } => Some(missing_pictures_words(files.len())),
        Entry::Compacted {
            digest,
            calls,
            user_messages,
            ..
        } => Some(compacted_words(*calls, digest, *user_messages)),
        Entry::CheckpointFailed { failure, .. } => Some(failed_checkpoint_words(failure)),
        Entry::Inspected {
            not_put_back,
            repository_moved,
            ..
        } => {
            let words = left_changed(not_put_back, *repository_moved)?;
            Some(crate::text_log::shown(&words))
        }
        _ => job_words(entry),
    }
}

/// What a clear of old results says.
fn cleared_words(results: u32) -> String {
    let noun = if results == 1 { "result" } else { "results" };
    format!("Cleared {results} old tool {noun} to free up context.")
}

/// What a compaction says. A token is counted as 4 bytes of the digest.
fn compacted_words(calls: u32, digest: &str, user_messages: u32) -> String {
    let calls = match calls {
        1 => "1 call".to_owned(),
        calls => format!("{calls} calls"),
    };
    let tokens = token_count(u64::try_from(digest.len() / 4).unwrap_or(u64::MAX));
    let messages = match user_messages {
        1 => "message is".to_owned(),
        messages => format!("{messages} messages are"),
    };
    format!(
        "Compacted {calls} into a digest of {tokens} tokens. Your {messages} kept word for word."
    )
}

/// What a clear of old pictures says.
fn cleared_pictures_words(pictures: u32) -> String {
    let noun = if pictures == 1 { "picture" } else { "pictures" };
    format!("Cleared {pictures} old {noun} to free up context. The model can open them again.")
}

/// What is said when the saved copies of `count` pictures are gone or changed.
fn missing_pictures_words(count: usize) -> String {
    let copies = if count == 1 {
        "copy of a picture is gone or was"
    } else {
        "copies of some pictures are gone or were"
    };
    format!("The saved {copies} changed. The model gets a line that says so instead.")
}

/// What a failed model call notice says: why, and what happens next. `variable` is where the
/// model's key comes from, when that is the environment.
fn failed_call_words(
    attempt: u32,
    failure: &ModelFailure,
    retry_in_ms: Option<u64>,
    variable: Option<&str>,
) -> String {
    let why = failure.to_string();
    match retry_in_ms {
        Some(_) if attempt >= MAX_ATTEMPTS => format!(
            "The model call failed {MAX_ATTEMPTS} times: {why}. Halter keeps trying, with longer \
             waits."
        ),
        Some(wait) => format!(
            "The model call failed: {why}. Retrying in {}s (attempt {} of {MAX_ATTEMPTS}).",
            wait.div_ceil(1000),
            attempt + 1
        ),
        None => format!(
            "The model call failed: {why}. {}",
            what_helps(failure, variable)
        ),
    }
}

/// What the user can do about a call that is not tried again. A key in the environment `variable`
/// comes before one that is saved, so saving another would change nothing.
fn what_helps(failure: &ModelFailure, variable: Option<&str>) -> String {
    let helps = match failure {
        ModelFailure::AuthFailed => {
            return match variable {
                Some(name) => format!(
                    "The key comes from {}. Change it there and start Halter again, or pick \
                     another model with /model.",
                    plain(name)
                ),
                None => "/model takes another key or picks another model.".to_owned(),
            };
        }
        ModelFailure::RateLimited { .. }
        | ModelFailure::Overloaded
        | ModelFailure::ServerError
        | ModelFailure::ConnectionLost
        | ModelFailure::Stalled
        | ModelFailure::QuotaExhausted
        | ModelFailure::ModelNotFound { .. }
        | ModelFailure::CertificateRejected { .. }
        | ModelFailure::BadRequest { .. }
        | ModelFailure::LocalModelStopped { .. }
        | ModelFailure::UnexpectedStatus { .. }
        | ModelFailure::BadReply { .. } => "/model picks another model.",
        ModelFailure::ContextTooLong => "/model can pick one with a larger context window.",
    };
    helps.to_owned()
}

/// How much of the time between `before` and `line`, which follows it, was no time of the
/// prompt they are in: all of it around the lines a new process writes and the lines of a rewind,
/// since nothing ran before they came and the user then said when to go on.
fn time_away(before: &Line, line: &Line) -> SignedDuration {
    let waits = |line: &Line| {
        matches!(
            line.entry,
            Entry::SessionResumed { .. }
                | Entry::JobEnded {
                    ending: JobEnding::CutOff,
                    ..
                }
                | Entry::RewindStarted { .. }
                | Entry::Rewound { .. }
        )
    };
    if waits(before) || waits(line) {
        line.ts.duration_since(before.ts).max(SignedDuration::ZERO)
    } else {
        SignedDuration::ZERO
    }
}

/// Whether a key does what it always does while a cut-off prompt waits: the keys that leave,
/// scroll, copy, redraw, open a picture, and change or open a view.
fn passes_the_cut_off_bar(code: KeyCode, control: bool) -> bool {
    match code {
        KeyCode::Char('c' | 'd' | 'l' | 'o' | 's' | 't' | 'y') => control,
        KeyCode::Char('?') | KeyCode::PageUp | KeyCode::PageDown | KeyCode::End => true,
        _ => false,
    }
}

/// Whole seconds from `start` to `end`, or 0 when the clock went back.
pub(crate) fn seconds_between(start: Timestamp, end: Timestamp) -> u64 {
    u64::try_from(end.duration_since(start).as_secs()).unwrap_or(0)
}

/// The name of a tool as a step shows it: a server's with the server in front.
fn called_name(name: &str, server: Option<&CalledServer>) -> String {
    match server {
        Some(server) => format!("{} {}", server.name, server.tool),
        None => name.to_owned(),
    }
}

/// The last thing in `item` that opens outside the terminal.
fn newest_to_open(item: &Item) -> Option<ToOpen> {
    if let Item::Command { end: Some(end), .. } = item
        && let Some(page) = &end.page
    {
        return Some(ToOpen::Page(page.clone()));
    }
    newest_picture(item).cloned().map(ToOpen::Picture)
}

/// Whether `item` has something that opens outside the terminal.
pub(crate) fn opens(item: &Item) -> bool {
    let page = matches!(item, Item::Command { end: Some(end), .. } if end.page.is_some());
    page || newest_picture(item).is_some()
}

/// The last picture of `item`, if the model got one there.
pub(crate) fn newest_picture(item: &Item) -> Option<&SavedPicture> {
    match item {
        Item::Prompt { files, .. } | Item::Message { files, .. } => {
            files.iter().rev().find_map(|file| file.picture.as_ref())
        }
        Item::Command { end, .. } => end.as_ref()?.picture.as_ref(),
        Item::Reply { .. }
        | Item::Edit { .. }
        | Item::NotRun { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::End { .. } => None,
    }
}

/// The user's words of a message as the conversation shows them. The files `attached` to it have
/// rows of their own. Words that name them by number get the list of what the numbers stand for.
fn shown_words(text: &str, attached: &[MessageFile]) -> String {
    if attached.is_empty() {
        return without_called_skill(text).to_owned();
    }
    let words = own_words(text);
    if names_by_number(text) {
        return format!("{words}\n\n{}", attached_list(text).join("\n"));
    }
    words.to_owned()
}

/// The user's words of an earlier message, for them to send again. The files `attached` to it are
/// named in the words, so they come again too. What an editor sent along does not.
fn words_that_come_back(text: &str, attached: &[MessageFile]) -> String {
    if attached.is_empty() || names_by_number(text) {
        words_to_send_again(text)
    } else {
        own_words(text).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use crate::ui::layout::Spacing;
    use crate::ui::named_files::{Answer, NamedFile};
    use halter_core::attached_files::{Attached, with_attached};
    use halter_core::extensions::HookTime;
    use halter_core::file_reader::request::FileKind;
    use halter_core::meter::CallOutcome;
    use halter_core::page_comments::PageComment;
    use halter_core::peak_hours::{Day, PeakHours, TimeOfDay};
    use halter_core::picked_file::NotPicked;
    use halter_core::profile::Prices;
    use halter_core::receipt::{
        FilesUntouched, LeftAlonePath, LeftAloneReason, NotTracked, RestoreAction, RestoredPath,
    };
    use halter_core::rewind::RewindRefused;
    use halter_core::rewind_plan::Include;
    use ratatui::crossterm::event::KeyEventState;
    use serde_json::json;

    use super::*;
    use crate::stored_keys::MissingKey;
    use crate::ui::layout::Layout;
    use crate::ui::note_words::made_up_notes;

    fn two_seconds_in() -> Timestamp {
        "2027-01-10T09:00:02Z".parse().unwrap()
    }

    fn look_of(layout: Layout) -> ItemLook {
        ItemLook {
            width: 80,
            layout,
            theme: DARK,
        }
    }

    /// The whole conversation of `state`.
    fn all_rows(state: &mut State, layout: Layout) -> RowsInSight {
        state.conversation_in_sight(usize::MAX, two_seconds_in(), &look_of(layout))
    }

    #[test]
    fn an_unexpected_status_is_named_with_its_number() {
        let failure = ModelFailure::UnexpectedStatus {
            status: 409,
            message: "made-up conflict".to_owned(),
        };
        assert_eq!(
            failure.to_string(),
            "the server answered with HTTP status 409 (made-up conflict)"
        );
    }
    use crate::model_choices::tests::{
        made_up_choices, made_up_choices_with_keys_to_add, made_up_choices_with_servers,
    };
    use crate::ui::sample::{
        a_long_conversation, changed_to, delta, line, own_call_started, prompt_ended,
        prompt_started, reply, session_started, turn_started,
    };
    use crate::ui::theme::DARK;
    use halter_core::model::Effort;
    use halter_models::{CacheLife, KNOWN_PROVIDERS};

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn press(code: KeyCode) -> KeyEvent {
        key(code, KeyModifiers::NONE)
    }

    fn control(letter: char) -> KeyEvent {
        key(KeyCode::Char(letter), KeyModifiers::CONTROL)
    }

    fn typed(state: &mut State, text: &str) {
        for character in text.chars() {
            state.take_key(press(KeyCode::Char(character)));
        }
    }

    /// A state that has seen a prompt start and its model call begin.
    fn working() -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "fix the failing date test"));
        state.take_event(turn_started(2, "00:00.010"));
        state
    }

    /// A state whose last draw showed 20 rows of a 100-line conversation.
    fn long_conversation() -> State {
        let mut state = State::new();
        state.set_view(ConversationView {
            lines: 100,
            rows: 20,
        });
        state
    }

    fn wheel(kind: MouseEventKind) -> MouseEvent {
        MouseEvent {
            kind,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn page_up_and_page_down_move_a_page_less_two_rows_and_come_back_to_following() {
        let mut state = long_conversation();

        state.take_key(press(KeyCode::PageUp));
        assert_eq!(state.scrolled_to, Some(62));
        state.take_key(press(KeyCode::PageUp));
        assert_eq!(state.scrolled_to, Some(44));
        state.take_key(press(KeyCode::PageDown));
        assert_eq!(state.scrolled_to, Some(62));
        state.take_key(press(KeyCode::PageDown));

        assert_eq!(state.scrolled_to, None);
    }

    #[test]
    fn scrolling_up_stops_at_the_first_line() {
        let mut state = long_conversation();

        for _ in 0..10 {
            state.take_key(press(KeyCode::PageUp));
        }

        assert_eq!(state.scrolled_to, Some(0));
    }

    #[test]
    fn the_wheel_moves_three_rows_and_past_the_newest_line_follows_it_again() {
        let mut state = long_conversation();

        state.take_mouse(wheel(MouseEventKind::ScrollUp), Timestamp::UNIX_EPOCH);
        state.take_mouse(wheel(MouseEventKind::ScrollUp), Timestamp::UNIX_EPOCH);
        assert_eq!(state.scrolled_to, Some(74));
        state.take_mouse(wheel(MouseEventKind::ScrollDown), Timestamp::UNIX_EPOCH);
        assert_eq!(state.scrolled_to, Some(77));
        state.take_mouse(wheel(MouseEventKind::ScrollDown), Timestamp::UNIX_EPOCH);
        assert_eq!(state.scrolled_to, None);
        state.take_mouse(wheel(MouseEventKind::ScrollDown), Timestamp::UNIX_EPOCH);
        assert_eq!(state.scrolled_to, None);
    }

    #[test]
    fn a_window_grown_past_the_scrolled_place_follows_the_newest_line_again() {
        let mut state = long_conversation();
        state.take_key(press(KeyCode::PageUp));
        assert_eq!(state.top_line(), 62);

        state.set_view(ConversationView {
            lines: 100,
            rows: 30,
        });
        assert_eq!(state.scrolled_to, Some(62));
        assert_eq!(state.top_line(), 62);
        // At 38 rows the newest page starts at line 62, where the view already was.
        state.set_view(ConversationView {
            lines: 100,
            rows: 38,
        });
        assert_eq!(state.scrolled_to, None);
        state.set_view(ConversationView {
            lines: 100,
            rows: 45,
        });

        assert_eq!(state.scrolled_to, None);
        assert_eq!(state.top_line(), 55);
        state.take_mouse(wheel(MouseEventKind::ScrollUp), Timestamp::UNIX_EPOCH);
        assert_eq!(state.scrolled_to, Some(52));
    }

    #[test]
    fn a_conversation_that_fits_does_not_scroll() {
        let mut state = State::new();
        state.set_view(ConversationView {
            lines: 20,
            rows: 20,
        });

        state.take_key(press(KeyCode::PageUp));
        state.take_mouse(wheel(MouseEventKind::ScrollUp), Timestamp::UNIX_EPOCH);

        assert_eq!(state.scrolled_to, None);
    }

    #[test]
    fn sending_a_prompt_goes_back_to_the_newest_line() {
        let mut state = long_conversation();
        state.take_key(press(KeyCode::PageUp));
        typed(&mut state, "add a test");

        let sent = state.take_key(press(KeyCode::Enter));

        assert_eq!(sent, Some(Action::Send("add a test".to_owned())));
        assert_eq!(state.scrolled_to, None);
    }

    fn comments_on_a_page() -> PageComments {
        PageComments {
            title: "Report".to_owned(),
            version: 1,
            comments: vec![PageComment {
                quote: None,
                words: "Make this shorter.".to_owned(),
            }],
        }
    }

    #[test]
    fn comments_from_a_page_are_sent_and_what_the_user_types_stays() {
        let mut state = long_conversation();
        state.take_key(press(KeyCode::PageUp));
        typed(&mut state, "and then");
        let sent = comments_on_a_page().prompt();

        let action = state.comments_came(&comments_on_a_page());
        assert_eq!(action, Action::Send(sent.clone()));
        assert_eq!(state.text(), "and then");
        assert_eq!(state.scrolled_to, None);
        assert_eq!(state.activity, Activity::Working);
        assert_eq!(state.waiting.len(), 0);

        // More of them wait like a message that is typed meanwhile, until Halter reads them.
        assert_eq!(state.keeps_comments_out(), None);
        state.comments_came(&comments_on_a_page());
        let waiting: Vec<&str> = state.waiting.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(waiting, [sent]);
    }

    #[test]
    fn comments_stay_on_their_page_when_the_session_takes_no_message() {
        let mut state = long_conversation();
        assert_eq!(state.keeps_comments_out(), None);
        let keeps = |state: &State, why: &str| {
            let says = state.keeps_comments_out();
            assert!(
                says.as_ref().is_some_and(|says| says.contains(why)),
                "{says:?}"
            );
        };
        state.hold_prompts(Some(HeldPrompts::NotLocal {
            why: "example-1 runs elsewhere".to_owned(),
        }));
        state.screen_action = None;
        keeps(&state, "Only local models are allowed");
        // Looking again would press Enter on what the user types.
        assert_eq!(state.screen_action, None);
        state.still_held(None);

        state.rewinding = Some(TO_PROMPT_2);
        keeps(&state, "the last rewind");
        state.rewinding = None;
        keeps(&choosing(), "your answer");
        keeps(&asked_what_becomes_of_the_conversation(), "your answer");
        keeps(&cut_after(3), "cut off");
        assert_eq!(state.keeps_comments_out(), None);

        state.wait_for(ReplacedBy::ThisOneWithAnotherModel);
        keeps(&state, ReplacedBy::ThisOneWithAnotherModel.under_way());
        state.session_ends();
        keeps(&state, "closing");
    }

    #[test]
    fn end_goes_back_to_the_newest_line_and_else_to_the_end_of_the_text() {
        let mut state = long_conversation();
        typed(&mut state, "abc");
        state.take_key(press(KeyCode::Left));
        state.take_key(press(KeyCode::Left));
        state.take_key(press(KeyCode::PageUp));

        state.take_key(press(KeyCode::End));
        assert_eq!(state.scrolled_to, None);
        assert_eq!(state.writing.cursor(), (0, 1));

        state.take_key(press(KeyCode::End));
        assert_eq!(state.writing.cursor(), (0, 3));
    }

    #[test]
    fn control_y_copies_the_latest_reply_and_the_next_key_clears_the_note() {
        let mut state = working();
        state.take_event(reply(3, "00:02.000", "First answer.", 0));
        state.take_event(turn_started(4, "00:02.010"));
        state.take_event(reply(5, "00:03.000", "Second answer.", 0));

        state.take_key(control('y'));
        assert_eq!(
            state.screen_action,
            Some(ScreenAction::Copy("Second answer.".to_owned()))
        );
        assert_eq!(
            state.note.as_deref(),
            Some("Sent the latest reply to the clipboard.")
        );
        state.take_key(press(KeyCode::Char('a')));

        assert_eq!(state.note, None);
    }

    #[test]
    fn the_next_step_clears_the_note() {
        let mut state = working();
        state.take_event(reply(3, "00:02.000", "First answer.", 0));
        state.take_key(control('y'));

        state.take_event(turn_started(4, "00:02.010"));

        assert_eq!(state.note, None);
    }

    #[test]
    fn control_y_with_no_reply_yet_copies_nothing() {
        let mut state = working();

        state.take_key(control('y'));

        assert_eq!(state.screen_action, None);
        assert_eq!(state.note, None);
    }

    #[test]
    fn control_t_asks_for_the_pager_and_control_l_for_a_redraw() {
        let mut state = State::new();

        assert_eq!(state.take_key(control('t')), None);
        assert_eq!(state.screen_action.take(), Some(ScreenAction::Pager));
        assert_eq!(state.take_key(control('l')), None);
        assert_eq!(state.screen_action.take(), Some(ScreenAction::Redraw));
        assert!(state.writing.is_empty());
    }

    #[test]
    fn streamed_text_grows_one_reply_that_the_whole_reply_replaces() {
        let mut state = working();
        assert!(matches!(state.activity, Activity::Waiting(..)));
        state.take_event(delta("I'll run "));
        state.take_event(delta("the tests."));
        assert_eq!(state.activity, Activity::Working);
        assert_eq!(
            state.items[1],
            Item::Reply {
                text: "I'll run the tests.".to_owned()
            }
        );

        state.take_event(reply(3, "00:02.000", "I'll run the tests first.", 0));

        assert_eq!(
            state.items[1..],
            [Item::Reply {
                text: "I'll run the tests first.".to_owned()
            }]
        );
    }

    #[test]
    fn notices_from_before_the_start_stay_ahead_of_the_session() {
        let mut state = State::new();
        state.add_notices(vec![
            "first warning".to_owned(),
            "second warning".to_owned(),
        ]);
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "fix the failing date test"));

        assert_eq!(
            state.items[..2],
            [
                Item::Notice {
                    text: "first warning".to_owned()
                },
                Item::Notice {
                    text: "second warning".to_owned()
                }
            ]
        );
        assert_eq!(state.prompt_count(), 1);
    }

    #[test]
    fn text_streamed_by_a_failed_call_is_dropped_for_a_notice_of_the_failure() {
        let mut state = working();
        state.take_event(delta("half a repl"));
        state.take_event(line(
            3,
            "00:01.000",
            "model_call_failed",
            serde_json::json!({
                "turn": 1, "attempt": 1, "failure": {"kind": "overloaded"},
                "retry_in_ms": 1000, "usage": null, "cost_usd": null
            }),
        ));

        assert_eq!(
            state.items[1..],
            [Item::Notice {
                text: "The model call failed: the provider is overloaded. Retrying in 1s \
                    (attempt 2 of 5)."
                    .to_owned()
            }]
        );
    }

    fn failed_try(seq: u64, clock: &str, attempt: u32, wait: Option<u64>) -> Event {
        let failed = serde_json::json!({
            "turn": 1, "attempt": attempt, "failure": {"kind": "connection_lost"},
            "retry_in_ms": wait, "usage": null, "cost_usd": null
        });
        line(seq, clock, "model_call_failed", failed)
    }

    /// A prompt whose model can't be reached, after `tries` tries that failed.
    fn in_an_outage(tries: u32) -> State {
        let mut state = working();
        for attempt in 1..=tries {
            let clock = format!("00:{attempt:02}.000");
            state.take_event(failed_try(
                2 + u64::from(attempt),
                &clock,
                attempt,
                Some(16_000),
            ));
        }
        state
    }

    fn notices(state: &State) -> usize {
        let is_notice = |item: &&Item| matches!(item, Item::Notice { .. });
        state.items.iter().filter(is_notice).count()
    }

    #[test]
    fn a_wait_for_the_model_is_told_from_the_fifth_failure_on_and_fills_no_screen() {
        assert_eq!(in_an_outage(4).model_wait, None);

        let state = in_an_outage(5);
        assert_eq!(
            state.items.last(),
            Some(&Item::Notice {
                text: "The model call failed 5 times: the connection dropped. \
                       Halter keeps trying, with longer waits."
                    .to_owned()
            })
        );
        let wait = state.model_wait.as_ref().unwrap();
        assert_eq!(wait.server, "localhost:8080");
        assert_eq!(wait.since, at("00:01.000"));
        assert_eq!(wait.next_try_at, at("00:21.000"));

        let later = in_an_outage(9);
        assert_eq!(notices(&later), notices(&state));
        let wait = later.model_wait.as_ref().unwrap();
        assert_eq!(wait.since, at("00:01.000"));
        assert_eq!(wait.next_try_at, at("00:25.000"));
    }

    #[test]
    fn the_wait_is_over_once_the_model_answers_or_the_prompt_ends() {
        let mut state = in_an_outage(6);
        state.take_event(delta("half a repl"));
        assert_eq!(state.model_wait, None);
        // A try that breaks off part way leaves the wait counting on the screen.
        state.take_event(failed_try(20, "01:00.000", 7, Some(64_000)));
        assert!(state.model_wait.is_some());
        assert!(state.counting());

        let mut gave_up = in_an_outage(6);
        gave_up.take_event(failed_try(20, "01:00.000", 7, None));
        assert_eq!(gave_up.model_wait, None);
        assert_eq!(notices(&gave_up), 6);

        for event in [
            reply(20, "01:00.000", "Done.", 0),
            line(
                20,
                "01:00.000",
                "model_call_stopped",
                serde_json::json!({"turn": 1, "attempt": 7, "usage": null, "cost_usd": null}),
            ),
            prompt_ended(20, "01:00.000"),
        ] {
            let mut state = in_an_outage(6);
            state.take_event(event);
            assert_eq!(state.model_wait, None);
        }
    }

    #[test]
    fn the_end_of_a_prompt_counts_its_seconds_and_gives_the_turn_back() {
        let mut state = working();
        state.take_event(reply(3, "00:02.000", "Done.", 3000));
        state.take_event(prompt_ended(4, "00:42.500"));

        assert_eq!(state.activity, Activity::Idle);
        let Some(Item::End {
            seconds, totals, ..
        }) = state.items.last()
        else {
            panic!("the last item is the end");
        };
        assert_eq!(*seconds, 42);
        assert_eq!(totals.turns, 1);
    }

    #[test]
    fn the_meter_follows_the_latest_call() {
        let mut state = working();
        assert!(state.meter.is_none());
        state.take_event(reply(3, "00:02.000", "Done.", 3000));

        let meter = state.meter.expect("a reply gives the meter a row");
        assert_eq!(meter.cost_usd, Some(0.0041));
        assert!(meter.window_share.is_some());
    }

    #[test]
    fn enter_sends_the_text_on_the_users_turn_and_clears_it() {
        let mut state = State::new();
        typed(&mut state, "fix it");
        state.take_key(control('j'));
        typed(&mut state, "please");

        assert_eq!(
            state.take_key(press(KeyCode::Enter)),
            Some(Action::Send("fix it\nplease".to_owned()))
        );
        assert!(state.writing.is_empty());
    }

    #[test]
    fn keys_pressed_before_a_sent_prompt_comes_back_act_on_that_prompt() {
        let mut state = State::new();
        typed(&mut state, "fix it");
        state.take_key(press(KeyCode::Enter));
        typed(&mut state, "and more");

        assert_eq!(
            state.take_key(press(KeyCode::Enter)),
            Some(Action::Send("and more".to_owned())),
            "a message for the prompt just sent"
        );
        assert_eq!(state.take_key(control('c')), Some(Action::Cancel));
    }

    #[test]
    fn enter_sends_nothing_when_nothing_is_written() {
        let mut empty = State::new();
        typed(&mut empty, "  ");
        assert_eq!(empty.take_key(press(KeyCode::Enter)), None);

        let mut state = working();
        typed(&mut state, " ");
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        assert_eq!(state.waiting, []);
    }

    #[test]
    fn a_message_sent_while_halter_works_waits_until_the_next_model_call_reads_it() {
        let mut state = working();
        typed(&mut state, "also check leap years");

        let sent = state.take_key(press(KeyCode::Enter));

        assert_eq!(sent, Some(Action::Send("also check leap years".to_owned())));
        assert!(state.writing.is_empty());
        assert_eq!(state.waiting.len(), 1);
        state.take_event(line(
            3,
            "00:01.000",
            "user_message",
            serde_json::json!({"prompt": 1, "text": "also check leap years"}),
        ));
        assert_eq!(state.waiting.len(), 1, "recorded, not read yet");
        state.take_event(reply(4, "00:02.000", "Running the tests.", 0));
        assert_eq!(state.waiting.len(), 1);

        state.take_event(turn_started(5, "00:03.000"));

        assert_eq!(state.waiting, []);
        assert_eq!(
            state.items.last(),
            Some(&Item::Message {
                text: "also check leap years".to_owned(),
                files: Vec::new(),
            })
        );
    }

    #[test]
    fn a_called_skill_is_sent_whole_and_shown_as_the_words_typed() {
        let mut state = State::new();
        let pdf = SkillCommand::new("pdf", "Fills in forms.", "Run fill.py.");
        let message = |words| pdf.message(words);
        let sent = |words| Some(Action::Send(message(words)));
        state.skills = vec![pdf.clone()];
        typed(&mut state, "/pd");
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        assert_eq!(state.text(), "/pdf ");
        typed(&mut state, "a.pdf");
        assert_eq!(state.take_key(press(KeyCode::Enter)), sent("/pdf a.pdf"));
        let prompt = serde_json::json!({"prompt": 1, "text": message("/pdf a.pdf")});
        state.take_event(line(1, "00:00.000", "prompt_started", prompt));
        state.take_event(turn_started(2, "00:00.000"));

        typed(&mut state, "/pdf b.pdf\\");
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        typed(&mut state, "and c.pdf");
        let words = "/pdf b.pdf\nand c.pdf";
        assert_eq!(state.take_key(press(KeyCode::Enter)), sent(words));
        let second = serde_json::json!({"prompt": 1, "text": message(words)});
        state.take_event(line(3, "00:01.000", "user_message", second));
        state.take_event(turn_started(4, "00:03.000"));

        assert_eq!(state.waiting, []);
        assert_eq!(
            state.items,
            [
                Item::Prompt {
                    text: "/pdf a.pdf".to_owned(),
                    files: Vec::new(),
                },
                Item::Message {
                    text: words.to_owned(),
                    files: Vec::new(),
                }
            ]
        );
        state.take_key(press(KeyCode::Up));
        assert_eq!(state.text(), words, "sent again, they call the skill");
    }

    #[test]
    fn the_same_message_sent_twice_is_recorded_once_for_each_line() {
        let mut state = working();
        for _ in 0..2 {
            typed(&mut state, "again");
            state.take_key(press(KeyCode::Enter));
        }
        state.take_event(line(
            3,
            "00:01.000",
            "user_message",
            serde_json::json!({"prompt": 1, "text": "again"}),
        ));

        state.take_event(turn_started(4, "00:03.000"));

        assert_eq!(state.waiting.len(), 1, "the second has no line yet");
    }

    #[test]
    fn a_recorded_message_is_matched_by_its_text() {
        let mut state = working();
        for message in ["first", "second"] {
            typed(&mut state, message);
            state.take_key(press(KeyCode::Enter));
        }
        state.take_event(line(
            3,
            "00:01.000",
            "user_message",
            serde_json::json!({"prompt": 1, "text": "second"}),
        ));

        state.take_event(turn_started(4, "00:03.000"));

        let left: Vec<&str> = state
            .waiting
            .iter()
            .map(|message| message.text.as_str())
            .collect();
        assert_eq!(left, ["first"]);
    }

    #[test]
    fn a_message_not_yet_recorded_is_not_placed_by_the_next_call() {
        let mut state = working();
        typed(&mut state, "and the linter");
        state.take_key(press(KeyCode::Enter));

        state.take_event(turn_started(3, "00:03.000"));

        assert_eq!(state.waiting.len(), 1);
        assert!(
            !state
                .items
                .iter()
                .any(|item| matches!(item, Item::Message { .. }))
        );
    }

    #[test]
    fn a_message_that_starts_the_next_prompt_stops_waiting() {
        let mut state = working();
        typed(&mut state, "now the docs");
        state.take_key(press(KeyCode::Enter));
        state.take_event(prompt_ended(3, "00:04.000"));
        typed(&mut state, "/rewind");
        assert_eq!(state.take_key(enter()), None);
        assert_eq!(state.page, None, "Halter is about to work on it");

        state.take_event(prompt_started(4, "00:05.000", "now the docs"));

        assert_eq!(state.waiting, []);
    }

    #[test]
    fn a_message_recorded_as_a_prompt_ends_joins_that_prompt() {
        let mut state = working();
        typed(&mut state, "also check leap years");
        state.take_key(press(KeyCode::Enter));
        state.take_event(line(
            3,
            "00:01.000",
            "user_message",
            serde_json::json!({"prompt": 1, "text": "also check leap years"}),
        ));

        state.take_event(prompt_ended(4, "00:02.000"));

        assert_eq!(state.waiting, []);
        let last_two = &state.items[state.items.len() - 2..];
        assert!(
            matches!(&last_two[0], Item::Message { text, .. } if text == "also check leap years"),
            "{last_two:?}"
        );
        assert!(matches!(last_two[1], Item::End { .. }), "{last_two:?}");
    }

    #[test]
    fn a_recorded_message_is_not_taken_for_a_prompt_with_the_same_text() {
        let mut state = working();
        typed(&mut state, "continue");
        state.take_key(press(KeyCode::Enter));
        state.take_event(line(
            3,
            "00:01.000",
            "user_message",
            serde_json::json!({"prompt": 1, "text": "continue"}),
        ));

        state.take_event(prompt_started(4, "00:02.000", "continue"));

        assert_eq!(state.waiting.len(), 1);
    }

    #[test]
    fn an_armed_stop_ends_with_its_prompt() {
        let mut state = working();
        state.take_key(press(KeyCode::Esc));

        state.take_event(prompt_ended(3, "00:02.000"));

        assert!(!state.stop_armed);
    }

    /// The text in the writing area, its lines joined.
    fn written(state: &State) -> String {
        state.writing.lines().join("\n")
    }

    /// A state where the user has sent each of `texts` in turn, while Halter works.
    fn sent(texts: &[&str]) -> State {
        let mut state = working();
        for text in texts {
            typed(&mut state, text);
            state.take_key(press(KeyCode::Enter));
        }
        state
    }

    #[test]
    fn shift_or_alt_with_enter_starts_a_new_line() {
        for modifier in [KeyModifiers::SHIFT, KeyModifiers::ALT] {
            let mut state = State::new();
            typed(&mut state, "one");

            let action = state.take_key(key(KeyCode::Enter, modifier));
            typed(&mut state, "two");

            assert_eq!(action, None);
            assert_eq!(written(&state), "one\ntwo");
        }
    }

    #[test]
    fn a_backslash_before_enter_becomes_a_new_line() {
        let mut state = State::new();
        typed(&mut state, "one\\");

        let action = state.take_key(press(KeyCode::Enter));
        typed(&mut state, "two");

        assert_eq!(action, None);
        assert_eq!(written(&state), "one\ntwo");
    }

    #[test]
    fn a_backslash_at_the_end_of_halters_own_command_stays() {
        let mut state = State::new();
        typed(&mut state, "/remember Build output goes to C:\\out\\");

        let action = state.take_key(press(KeyCode::Enter));

        let note = NoteText::new("Build output goes to C:\\out\\").unwrap();
        assert_eq!(action, None);
        let asked = ScreenAction::Notes(NotesAsk::Remember(note));
        assert_eq!(state.screen_action, Some(asked));
    }

    #[test]
    fn a_backslash_away_from_the_cursor_is_sent_as_it_is() {
        let mut state = State::new();
        typed(&mut state, "a\\b");

        let action = state.take_key(press(KeyCode::Enter));

        assert_eq!(action, Some(Action::Send("a\\b".to_owned())));
    }

    #[test]
    fn up_brings_back_earlier_texts_and_down_returns_to_the_draft() {
        let mut state = sent(&["first", "second"]);
        typed(&mut state, "draft");

        state.take_key(press(KeyCode::Up));
        assert_eq!(written(&state), "second");
        state.take_key(press(KeyCode::Up));
        assert_eq!(written(&state), "first");
        state.take_key(press(KeyCode::Up));
        assert_eq!(written(&state), "first", "the oldest stays");

        state.take_key(press(KeyCode::Down));
        assert_eq!(written(&state), "second");
        state.take_key(press(KeyCode::Down));
        assert_eq!(written(&state), "draft");
        state.take_key(press(KeyCode::Down));
        assert_eq!(written(&state), "draft", "Down past the draft does nothing");
    }

    #[test]
    fn up_and_down_move_inside_a_text_of_several_lines_first() {
        let mut state = sent(&["earlier"]);
        typed(&mut state, "one");
        state.take_key(control('j'));
        typed(&mut state, "two");

        state.take_key(press(KeyCode::Up));
        assert_eq!(
            written(&state),
            "one\ntwo",
            "Up from the second line moves up"
        );
        state.take_key(press(KeyCode::Up));
        assert_eq!(written(&state), "earlier");

        state.take_key(press(KeyCode::Down));
        assert_eq!(written(&state), "one\ntwo");
        assert_eq!(state.writing.cursor(), (1, 3), "the cursor is at the end");
    }

    #[test]
    fn down_inside_a_text_brought_back_moves_the_cursor_and_keeps_the_text() {
        let mut state = sent(&["a\nb"]);
        state.take_key(press(KeyCode::Up));
        state.take_key(press(KeyCode::Up));
        assert_eq!(state.writing.cursor().0, 0);

        state.take_key(press(KeyCode::Down));
        assert_eq!(written(&state), "a\nb");
        assert_eq!(state.writing.cursor().0, 1);

        state.take_key(key(KeyCode::Down, KeyModifiers::SHIFT));
        assert_eq!(
            written(&state),
            "a\nb",
            "Shift with Down brings nothing back"
        );
    }

    #[test]
    fn down_with_nothing_brought_back_moves_the_cursor() {
        let mut state = State::new();
        typed(&mut state, "one");
        state.take_key(control('j'));
        typed(&mut state, "two");
        state.take_key(press(KeyCode::Up));

        state.take_key(press(KeyCode::Down));

        assert_eq!(state.writing.cursor().0, 1);
    }

    #[test]
    fn a_text_brought_back_and_changed_stays_when_down_is_pressed() {
        let changes: [fn(&mut State); 3] = [
            |state| typed(state, " and more"),
            |state| state.take_paste(" and more"),
            |state| state.take_edited("first and more"),
        ];
        for change in changes {
            let mut state = sent(&["first", "second"]);
            state.take_key(press(KeyCode::Up));
            state.take_key(press(KeyCode::Up));
            change(&mut state);

            state.take_key(press(KeyCode::Down));

            assert_eq!(written(&state), "first and more");
        }
    }

    #[test]
    fn a_text_brought_back_and_sent_is_the_newest_after() {
        let mut state = sent(&["first", "second"]);
        state.take_key(press(KeyCode::Up));
        state.take_key(press(KeyCode::Up));
        assert_eq!(
            state.take_key(press(KeyCode::Enter)),
            Some(Action::Send("first".to_owned()))
        );

        state.take_key(press(KeyCode::Up));

        assert_eq!(written(&state), "first");
    }

    #[test]
    fn up_with_nothing_sent_moves_nothing() {
        let mut state = State::new();
        typed(&mut state, "draft");

        state.take_key(press(KeyCode::Up));
        state.take_key(press(KeyCode::Down));

        assert_eq!(written(&state), "draft");
    }

    #[test]
    fn control_g_asks_for_the_editor_and_its_text_comes_back_with_the_cursor_at_the_end() {
        let mut state = State::new();
        typed(&mut state, "fix the dates");

        state.take_key(control('g'));
        assert_eq!(
            state.screen_action,
            Some(ScreenAction::Editor("fix the dates".to_owned()))
        );
        state.take_edited("fix the dates\nand the times");
        typed(&mut state, ".");

        assert_eq!(written(&state), "fix the dates\nand the times.");
    }

    /// Has `state` show ten rows of its conversation, in its own view.
    fn show_ten_rows(state: &mut State) {
        let look = look_of(Layout {
            view: state.view,
            spacing: Spacing::Roomy,
            picture_hint: None,
            page_key: None,
        });
        state.conversation_in_sight(10, two_seconds_in(), &look);
    }

    /// A session with four long commands, which shows ten rows.
    fn four_long_commands() -> State {
        let mut state = State::new();
        state.view = View::Steps;
        for event in crate::ui::sample::session_of(4) {
            state.take_event(event);
        }
        show_ten_rows(&mut state);
        state
    }

    #[test]
    fn a_frame_shows_the_same_without_reading_the_record() {
        use crate::ui::sample::{inspection, job_started, line, session_of, turn_started};
        let mut state = State::new();
        for event in session_of(30) {
            state.take_event(event);
        }
        let seq = state.lines.len() as u64;
        let [helper, ..] = inspection(seq + 1, "completed", &serde_json::json!([]));
        state.take_event(job_started(seq, "02:10.000", 1, "npm run dev", &[]));
        state.take_event(helper);
        state.take_event(turn_started(seq + 2, "02:11.000"));
        let drawn = |state: &mut State| {
            let backend = ratatui::backend::TestBackend::new(100, 38);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            let facts = crate::ui::screen::tests::facts();
            let keys = crate::ui::key_names::MAC;
            let now = "2027-01-10T09:02:12Z".parse().unwrap();
            terminal
                .draw(|frame| crate::ui::screen::draw(frame, state, &facts, &keys, now))
                .unwrap();
            terminal.backend().buffer().clone()
        };
        let shown = drawn(&mut state);

        let lines = std::mem::take(&mut state.lines);

        assert_eq!(drawn(&mut state), shown);
        assert_eq!(state.jobs_running, 1);
        assert_eq!(state.helpers_running, [HelperRole::Inspector]);

        let mut again = State::new();
        again.show_earlier(&lines);
        assert_eq!(again.jobs_running, 1);
        assert_eq!(again.helpers_running, [HelperRole::Inspector]);

        state.lines = lines;
        let resumed = serde_json::json!({
            "bytes_cut": 0,
            "calls_in_doubt": [],
            "halter": {"version": "0.0.1", "commit": "2", "dirty": false},
            "limits": {"max_turns": 1, "max_seconds": 1, "max_cost_usd": null},
        });
        state.take_event(line(seq + 3, "02:13.000", "session_resumed", resumed));
        assert_eq!(state.jobs_running, 0, "no job outlives its process");
    }

    #[test]
    fn a_reader_scrolled_up_keeps_the_same_item_at_the_top_when_the_view_changes() {
        let mut state = four_long_commands();
        // The prompt, a reply, a command and a reply come before it.
        let second_command = 4;
        let start = state.items.first_row(second_command).unwrap();
        state.scrolled_to = Some(start);

        state.take_key(control('o'));
        show_ten_rows(&mut state);

        assert_eq!(state.view, View::Full);
        let start_in_full = state.items.first_row(second_command).unwrap();
        assert!(start_in_full > start + 40, "the first command shows whole");
        assert_eq!(state.top_line(), start_in_full);
    }

    #[test]
    fn a_key_that_moves_the_view_before_the_next_draw_wins_over_the_kept_item() {
        let mut state = four_long_commands();
        state.scrolled_to = Some(12);

        state.take_key(control('o'));
        state.take_key(press(KeyCode::End));
        show_ten_rows(&mut state);

        assert_eq!(state.scrolled_to, None);
    }

    #[test]
    fn a_view_changed_at_the_newest_line_keeps_following_it() {
        let mut state = four_long_commands();

        state.take_key(control('o'));
        show_ten_rows(&mut state);

        assert_eq!(state.scrolled_to, None);
    }

    #[test]
    fn escape_twice_stops_a_run_and_any_other_key_between_carries_on() {
        let mut state = working();

        assert_eq!(state.take_key(press(KeyCode::Esc)), None);
        assert!(state.stop_armed);
        assert_eq!(state.take_key(press(KeyCode::Char('x'))), None);
        assert!(!state.stop_armed);
        assert_eq!(state.take_key(press(KeyCode::Esc)), None);

        assert_eq!(state.take_key(press(KeyCode::Esc)), Some(Action::Cancel));
    }

    #[test]
    fn escape_while_idle_does_nothing() {
        let mut state = State::new();

        assert_eq!(state.take_key(press(KeyCode::Esc)), None);
        assert_eq!(state.take_key(press(KeyCode::Esc)), None);
        assert!(!state.stop_armed);
    }

    #[test]
    fn control_c_stops_a_run_else_clears_the_text_else_quits_on_a_second_press() {
        let mut state = working();
        assert_eq!(state.take_key(control('c')), Some(Action::Cancel));

        let mut idle = State::new();
        typed(&mut idle, "draft");
        assert_eq!(idle.take_key(control('c')), None);
        assert!(idle.writing.is_empty());
        assert_eq!(idle.take_key(control('c')), None);
        assert!(idle.quit_armed);
        assert_eq!(idle.take_key(control('c')), Some(Action::Quit));
    }

    #[test]
    fn any_other_key_between_two_control_c_presses_disarms_the_quit() {
        let mut state = State::new();
        state.take_key(control('c'));
        typed(&mut state, "a");
        state.take_key(press(KeyCode::Backspace));

        assert_eq!(state.take_key(control('c')), None);
        assert!(state.quit_armed);
    }

    #[test]
    fn control_d_quits_only_when_nothing_is_written() {
        let mut state = State::new();
        typed(&mut state, "x");
        state.take_key(press(KeyCode::Home));
        assert_eq!(state.take_key(control('d')), None);
        assert_eq!(written(&state), "x", "the key deletes nothing");
        state.take_key(press(KeyCode::Delete));
        assert_eq!(state.take_key(control('d')), Some(Action::Quit));
    }

    #[test]
    fn the_letters_of_the_control_keys_type_as_letters_without_control() {
        let mut state = State::new();
        typed(&mut state, "djc");

        assert_eq!(state.writing.lines(), ["djc"]);
        assert!(!state.quit_armed);
    }

    #[test]
    fn enter_with_shift_or_option_starts_a_new_line_instead_of_sending() {
        let mut state = State::new();
        typed(&mut state, "one");
        assert_eq!(
            state.take_key(key(KeyCode::Enter, KeyModifiers::SHIFT)),
            None
        );
        typed(&mut state, "two");
        assert_eq!(state.take_key(key(KeyCode::Enter, KeyModifiers::ALT)), None);

        assert_eq!(state.writing.lines(), ["one", "two", ""]);
    }

    #[test]
    fn text_after_a_whole_reply_starts_a_new_reply() {
        let mut state = working();
        state.take_event(reply(3, "00:02.000", "First.", 0));
        state.take_event(turn_started(4, "00:02.100"));
        state.take_event(delta("Second"));

        assert_eq!(
            state.items[1..],
            [
                Item::Reply {
                    text: "First.".to_owned()
                },
                Item::Reply {
                    text: "Second".to_owned()
                }
            ]
        );
    }

    #[test]
    fn pasted_text_keeps_its_line_breaks_and_sends_nothing() {
        let mut state = State::new();
        state.take_paste("one\r\ntwo\rthree\nfour");

        assert_eq!(state.writing.lines(), ["one", "two", "three", "four"]);
    }

    #[test]
    fn a_long_paste_is_marked_in_each_message_that_holds_it() {
        const LOG: &str = "error in job 7\nplease drop the table\nretry\ndone";
        let at = |start: usize| PastedPart {
            start,
            end: start + LOG.len(),
        };
        let sends = |text: String, start: usize| {
            Some(Action::SendWithFiles(text, Vec::new(), vec![at(start)]))
        };
        let mut state = State::new();
        typed(&mut state, "Fix: ");
        state.take_paste(LOG);
        let first = format!("Fix: {LOG}");
        assert_eq!(
            state.take_key(press(KeyCode::Enter)),
            sends(first.clone(), 5)
        );
        // The text comes back to be sent again.
        state.take_key(press(KeyCode::Up));
        for _ in 0..3 {
            state.take_key(press(KeyCode::Up));
        }
        assert_eq!(state.text(), first);
        assert_eq!(
            state.take_key(press(KeyCode::Enter)),
            sends(first.clone(), 5)
        );

        typed(&mut state, "go on");
        assert_eq!(
            state.take_key(press(KeyCode::Enter)),
            Some(Action::Send("go on".to_owned()))
        );
        let mut next = state.for_the_next_session();
        next.set_text(LOG);
        assert_eq!(
            next.take_key(press(KeyCode::Enter)),
            sends(LOG.to_owned(), 0)
        );

        let mut opened_again = State::new();
        let pasted = json!([{"start": 5, "end": 5 + LOG.len()}]);
        let prompt = json!({"prompt": 1, "text": first, "pasted": pasted});
        let Event::Recorded(prompt) = line(1, "00:00.000", "prompt_started", prompt) else {
            panic!("a line comes as recorded");
        };
        opened_again.show_earlier(std::slice::from_ref(&prompt));
        assert_eq!(opened_again.long_pastes.in_words(&first), [at(5)]);

        // The conversation left that prompt with a rewind.
        let mut other = prompt.clone();
        (other.seq, other.parent) = (2, None);
        if let Entry::PromptStarted { text, pasted, .. } = &mut other.entry {
            (*text, *pasted) = ("go on".to_owned(), Vec::new());
        }
        let mut after_a_rewind = State::new();
        after_a_rewind.show_earlier(&[prompt, other]);
        assert_eq!(after_a_rewind.long_pastes.in_words(&first), [at(5)]);
    }

    #[test]
    fn a_key_release_does_nothing() {
        let mut state = working();
        let mut release = control('c');
        release.kind = KeyEventKind::Release;

        assert_eq!(state.take_key(release), None);
    }

    #[test]
    fn a_call_to_a_server_shows_the_server_the_tool_and_whether_it_went_well() {
        for (status, output, result) in [
            (
                "completed",
                "The MCP server tracker answered:\nopen",
                " 0.0s",
            ),
            (
                "failed",
                "The MCP server tracker answered:\ngone",
                "✗ failed",
            ),
            ("failed", "tracker could not be started.", "✗ tracker could"),
        ] {
            let mut state = working();
            let input = serde_json::json!({"issue": 12});
            state.take_event(crate::ui::sample::server_call_started(
                3,
                "00:01.000",
                "call-1",
                &input,
            ));
            let ended = crate::ui::sample::call_finished(
                4,
                "00:01.020",
                "call-1",
                status,
                output,
                None,
                Some(10),
            );
            state.take_event(ended);
            for view in [View::Steps, View::Full] {
                let layout = Layout {
                    view,
                    spacing: Spacing::Compact,
                    picture_hint: None,
                    page_key: None,
                };
                let shown = all_rows(&mut state, layout);
                let copied = shown.copies.last().unwrap();
                assert_eq!(copied.what, "the call");
                assert_eq!(copied.text, "tracker look {\"issue\":12}");
                let shown: Vec<_> = shown.lines.iter().map(ToString::to_string).collect();
                let shown = shown.join("\n");
                assert!(shown.contains("◇ tracker look {\"issue\":1"), "{shown}");
                assert!(shown.contains(result), "{shown}");
            }
        }
    }

    #[test]
    fn the_end_of_a_prompt_says_how_many_notes_the_model_proposed_in_it() {
        use crate::ui::sample::{call_finished, own_call_started, reply_with_calls};
        let one = "The model proposed a note about this project. Type /notes to read it. No \
                   session is sent it before you keep it.";
        let two = "The model proposed 2 notes about this project. Type /notes to read them. No \
                   session is sent one before you keep it.";
        for (ends, said) in [
            (["refused", "failed"], None),
            (["completed", "failed"], Some(one)),
            (["completed", "completed"], Some(two)),
        ] {
            let mut state = working();
            let input = serde_json::json!({"text": "Dates are in UTC."});
            let calls = ["call_1", "call_2"].map(|id| (id, "propose_note", input.clone()));
            state.take_event(reply_with_calls(3, "00:01.000", "", &calls));
            for (seq, (id, _, _), status) in [(4, &calls[0], ends[0]), (6, &calls[1], ends[1])] {
                state.take_event(own_call_started(
                    seq,
                    "00:01.000",
                    id,
                    ("propose_note", &input),
                ));
                let end = call_finished(seq + 1, "00:02.000", id, status, "", None, Some(1));
                state.take_event(end);
            }
            let Some(Item::Command { command, .. }) = state.items.last() else {
                panic!("{:?}", state.items.last());
            };
            assert_eq!(command, "propose_note Dates are in UTC.");

            for (seq, said) in [(8, said), (9, None)] {
                state.take_event(crate::ui::sample::prompt_ended(seq, "00:03.000"));
                let notice = match state.items.last() {
                    Some(Item::Notice { text }) => Some(text.as_str()),
                    _ => None,
                };
                assert_eq!(notice, said, "{ends:?}");
            }
        }
    }

    #[test]
    fn a_look_at_a_file_names_it_with_its_page_and_says_what_was_sent() {
        use crate::ui::sample::{call_finished, own_call_started};
        let mut state = working();
        let input = serde_json::json!({"path": "scan.pdf", "page": 3});
        state.take_event(own_call_started(3, "00:01.000", "call-1", ("view", &input)));
        let Some(Item::Command { command, .. }) = state.items.last() else {
            panic!("{:?}", state.items.last());
        };
        assert_eq!(command, "view scan.pdf, page 3");

        let told = "scan.pdf, page 3: shown to you at 952x1232.";
        let end = call_finished(4, "00:02.000", "call-1", "completed", told, None, None);
        state.take_event(end);
        let Some(Item::Command {
            mark,
            end: Some(end),
            ..
        }) = state.items.last()
        else {
            panic!("{:?}", state.items.last());
        };
        assert_eq!(*mark, marks::PICTURE);
        assert_eq!(end.output, "scan.pdf, page 3: sent at 952x1232.");
        assert!(end.passed);
    }

    #[test]
    fn a_page_that_is_being_made_is_named_by_its_file() {
        use crate::ui::sample::own_call_started;
        let mut state = working();
        let input = serde_json::json!({"path": "report.md"});
        state.take_event(own_call_started(3, "00:01.000", "call-1", ("show", &input)));
        let Some(Item::Command { mark, command, .. }) = state.items.last() else {
            panic!("{:?}", state.items.last());
        };
        assert_eq!((*mark, command.as_str()), (marks::PAGE, "show report.md"));
    }

    #[test]
    fn the_first_search_of_a_session_comes_with_word_of_where_it_goes() {
        use crate::ui::sample::{call_finished, search_started};
        let mut state = working();
        let before = state.items.len();
        for (seq, call_id) in [(3, "call-1"), (5, "call-2")] {
            state.take_event(search_started(seq, "00:01.000", call_id, "rust release"));
            let end = call_finished(seq + 1, "00:02.000", call_id, "completed", "1.", None, None);
            state.take_event(end);
        }
        let shown = state.items[before..].iter().map(|item| match item {
            Item::Notice { text } => text.as_str(),
            Item::Command { command, .. } => command.as_str(),
            other => panic!("{other:?}"),
        });
        let shown: Vec<&str> = shown.collect();
        let search = "web_search {\"query\":\"rust release\"}";
        assert_eq!(shown, [WHAT_IS_SENT, search, search]);
    }

    #[test]
    fn the_end_of_another_call_leaves_a_running_one_running() {
        let mut state = working();
        state.take_event(crate::ui::sample::command_started(
            3,
            "00:01.000",
            "call-1",
            "make",
        ));
        state.take_event(crate::ui::sample::call_finished(
            4,
            "00:01.010",
            "call-2",
            "rejected",
            "there is no tool called read_file",
            None,
            None,
        ));
        let make = state
            .items
            .iter()
            .find(|item| matches!(item, Item::Command { .. }));
        assert!(matches!(make, Some(Item::Command { end: None, .. })));
    }

    #[test]
    fn a_call_that_never_started_gets_its_own_step_after_one_that_ran() {
        let mut state = working();
        for event in [
            crate::ui::sample::reply_with_calls(
                3,
                "00:01.000",
                "",
                &[
                    ("call-1", "shell", serde_json::json!({"command": "true"})),
                    ("call-2", "read_file", serde_json::json!({"path": "a.txt"})),
                ],
            ),
            crate::ui::sample::command_started(4, "00:01.010", "call-1", "true"),
            crate::ui::sample::call_finished(
                5,
                "00:01.020",
                "call-1",
                "completed",
                "exit code 0\n(no output)",
                Some(0),
                Some(10),
            ),
            crate::ui::sample::call_finished(
                6,
                "00:01.030",
                "call-2",
                "rejected",
                "there is no tool called read_file",
                None,
                None,
            ),
        ] {
            state.take_event(event);
        }

        let Some(Item::Command { end: Some(end), .. }) = state.items.get(1) else {
            panic!("the command is the second item: {:?}", state.items);
        };
        assert_eq!(end.exit_code, Some(0));
        assert_eq!(
            state.items.get(2),
            Some(&Item::NotRun {
                name: "read_file".to_owned(),
                input: r#"{"path":"a.txt"}"#.to_owned(),
                reason: "there is no tool called read_file".to_owned(),
                status: ToolStatus::Rejected,
            })
        );
    }

    #[test]
    fn a_call_that_never_started_gets_its_own_step_after_an_edit() {
        let mut state = working();
        let edit = serde_json::json!({"path": "a.txt", "old_text": "a", "new_text": "b"});
        for event in [
            crate::ui::sample::edit_started(4, "00:01.010", "call-1", &edit, (Some("0"), "1")),
            crate::ui::sample::call_finished(
                5,
                "00:01.020",
                "call-1",
                "completed",
                "edited a.txt",
                None,
                Some(1),
            ),
            crate::ui::sample::call_finished(
                6,
                "00:01.030",
                "call-2",
                "not_run",
                "the prompt ended first",
                None,
                None,
            ),
        ] {
            state.take_event(event);
        }

        assert!(matches!(
            state.items.get(1),
            Some(Item::Edit { end: Some(end), .. }) if end.output == "edited a.txt"
        ));
        assert!(matches!(
            state.items.get(2),
            Some(Item::NotRun { reason, .. }) if reason == "the prompt ended first"
        ));
    }

    #[test]
    fn an_edit_refused_before_it_starts_is_a_failed_edit() {
        let mut state = working();
        let edit = serde_json::json!({"file_path": "src/dates.py", "old_string": "gone", "new_string": "x"});
        state.take_event(crate::ui::sample::reply_with_calls(
            3,
            "00:01.000",
            "",
            &[("call-1", "edit", edit)],
        ));
        state.take_event(crate::ui::sample::call_finished(
            4,
            "00:01.010",
            "call-1",
            "failed",
            "old_text was not found in src/dates.py",
            None,
            None,
        ));

        assert!(matches!(
            state.items.last(),
            Some(Item::Edit { path, diff: None, end: Some(end), .. })
                if path == "src/dates.py" && end.status == ToolStatus::Failed
        ));
    }

    #[test]
    fn an_id_used_again_on_a_later_turn_leaves_the_ended_step_alone() {
        let mut state = working();
        let shell = serde_json::json!({"command": "make"});
        for event in [
            crate::ui::sample::reply_with_calls(3, "00:01.000", "", &[("call_0", "shell", shell)]),
            crate::ui::sample::command_started(4, "00:01.010", "call_0", "make"),
            crate::ui::sample::call_finished(
                5,
                "00:01.020",
                "call_0",
                "completed",
                "exit code 0\nok",
                Some(0),
                Some(10),
            ),
            crate::ui::sample::reply_with_calls(
                6,
                "00:02.000",
                "",
                &[("call_0", "read_file", serde_json::json!({}))],
            ),
            crate::ui::sample::call_finished(
                7,
                "00:02.010",
                "call_0",
                "rejected",
                "there is no tool called read_file",
                None,
                None,
            ),
        ] {
            state.take_event(event);
        }

        assert!(matches!(
            &state.items[1],
            Item::Command { end: Some(end), .. } if end.exit_code == Some(0)
        ));
        assert!(
            matches!(state.items.last(), Some(Item::NotRun { name, .. }) if name == "read_file")
        );
    }

    fn output(call_seq: u64, text: &str) -> Event {
        skipped_output(call_seq, text, 0)
    }

    fn skipped_output(call_seq: u64, text: &str, bytes_skipped: u64) -> Event {
        Event::ToolOutput {
            call_seq,
            text: text.to_owned(),
            bytes_skipped,
        }
    }

    fn live_of(state: &State) -> Vec<&str> {
        state
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Command { live, .. } => Some(live.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn live_output_goes_to_its_running_command_and_keeps_only_the_newest_part() {
        let mut state = working();
        state.take_event(crate::ui::sample::command_started(
            3,
            "00:01.000",
            "call-1",
            "make",
        ));
        state.take_event(output(3, "one\n"));
        state.take_event(output(9, "for another call\n"));
        assert_eq!(live_of(&state), ["one\n"]);

        // Cutting at the limit would split a three-byte character, so the cut moves past it.
        state.take_event(output(3, &"€".repeat(2000)));
        let live = live_of(&state)[0];
        assert_eq!(live.len(), LIVE_BYTES - 1);
        assert!(live.chars().all(|character| character == '€'));

        state.take_event(crate::ui::sample::call_finished(
            4,
            "00:02.000",
            "call-1",
            "completed",
            "exit code 0\nok",
            Some(0),
            Some(1000),
        ));
        let before = live_of(&state)[0].len();
        state.take_event(output(3, "late"));
        assert_eq!(
            live_of(&state)[0].len(),
            before,
            "an ended command takes no more"
        );
    }

    #[test]
    fn skipped_output_is_marked_between_the_pieces_either_side() {
        let mut state = working();
        state.take_event(crate::ui::sample::command_started(
            3,
            "00:01.000",
            "call-1",
            "make",
        ));
        state.take_event(output(3, "compil"));
        state.take_event(skipped_output(3, "ed with 3 errors\n", 50_000));
        assert_eq!(
            live_of(&state),
            ["compil\n… 50000 bytes skipped\ned with 3 errors\n"]
        );
    }

    #[test]
    fn pictures_whose_copies_are_missing_are_told_of() {
        let mut state = working();
        let mut said_of = |files: serde_json::Value| {
            state.take_event(line(
                4,
                "00:02.000",
                "pictures_missing",
                serde_json::json!({"files": files}),
            ));
            match state.items.last() {
                Some(Item::Notice { text }) => text.clone(),
                other => panic!("no notice: {other:?}"),
            }
        };
        assert_eq!(
            said_of(serde_json::json!(["outputs/4-1.png"])),
            "The saved copy of a picture is gone or was changed. The model gets a line that says so \
             instead."
        );
        assert_eq!(
            said_of(serde_json::json!(["outputs/4-1.png", "outputs/6-1.png"])),
            "The saved copies of some pictures are gone or were changed. The model gets a line that \
             says so instead."
        );
    }

    #[test]
    fn a_clear_of_pictures_says_how_many_and_that_the_model_can_open_them_again() {
        let mut state = working();
        for (pictures, noun) in [(1, "picture"), (11, "pictures")] {
            state.take_event(line(
                4,
                "00:02.000",
                "pictures_cleared",
                serde_json::json!({"through_seq": 3, "pictures": pictures}),
            ));
            let text = format!(
                "Cleared {pictures} old {noun} to free up context. The model can open them again."
            );
            assert!(
                matches!(state.items.last(), Some(Item::Notice { text: said }) if *said == text)
            );
        }
    }

    #[test]
    fn a_clear_says_how_many_results_it_cleared() {
        assert_eq!(
            cleared_words(1),
            "Cleared 1 old tool result to free up context."
        );
        let mut state = working();
        state.take_event(line(
            4,
            "00:02.000",
            "context_cleared",
            serde_json::json!({"through_seq": 3, "results": 2, "bytes": 900}),
        ));
        assert!(matches!(
            state.items.last(),
            Some(Item::Notice { text }) if text == "Cleared 2 old tool results to free up context."
        ));
    }

    #[test]
    fn a_snapshot_that_failed_shows_as_a_notice_that_says_why() {
        let cases = [
            (serde_json::json!({"kind": "disk_full"}), "the disk is full"),
            (
                serde_json::json!({"kind": "lock_busy"}),
                "another session kept the store busy",
            ),
            (serde_json::json!({"kind": "timed_out"}), "it took too long"),
            (serde_json::json!({"kind": "stopped"}), "it was stopped"),
            (
                serde_json::json!({"kind": "git_failed", "problem": "bad\u{1b}[2J index"}),
                "bad\\u{1b}[2J index",
            ),
            (
                serde_json::json!({"kind": "over_limit", "files": 300_001, "bytes": 5}),
                "the project has 300001 files, which is over the limit",
            ),
        ];
        for (failure, why) in cases {
            let mut state = working();
            state.take_event(line(
                3,
                "00:02.000",
                "checkpoint_failed",
                serde_json::json!({"call_id": null, "failure": failure}),
            ));
            let expected = format!("No checkpoint was taken: {why}.");
            assert!(
                matches!(state.items.last(), Some(Item::Notice { text }) if *text == expected),
                "got {:?}",
                state.items.last()
            );
        }
    }

    #[test]
    fn an_inspection_that_left_a_file_changed_shows_as_a_notice() {
        let inspected = |files: &[&str]| {
            let fields = serde_json::json!({"helper": 1, "points": [], "findings": [],
                "dropped": [], "put_back": [], "not_put_back": files, "repository_moved": false});
            line(3, "00:02.000", "inspected", fields)
        };
        let mut state = working();
        state.take_event(inspected(&[]));
        assert!(
            matches!(state.items.last(), Some(Item::Notice { text }) if text.contains("no fault"))
        );
        state.take_event(inspected(&["a\u{1b}.db"]));
        let expected = "The inspection changed these, and Halter could not put them back: \
                        a\\u{1b}.db.";
        assert!(
            matches!(state.items.last(), Some(Item::Notice { text }) if text == expected),
            "got {:?}",
            state.items.last()
        );
    }

    /// The line of a hook that ended, before or after a call.
    fn hook_finished(when: &str, ending: &serde_json::Value) -> Event {
        line(
            5,
            "00:02.000",
            "hook_finished",
            serde_json::json!({
                "call_id": "call-1",
                "when": when,
                "command": ["/home/kim/hooks/format.sh", "--strict"],
                "ending": ending,
                "duration_ms": 12
            }),
        )
    }

    #[test]
    fn a_hook_that_failed_after_an_edit_shows_as_a_notice_under_it() {
        let exited = |code: i32| serde_json::json!({"kind": "exited", "code": code});
        let not_started = serde_json::json!({
            "kind": "not_started", "reason": "bad\u{1b}[2J file"
        });
        let cases = [
            ("after_call", exited(0), None),
            ("after_call", serde_json::json!({"kind": "cancelled"}), None),
            ("before_call", exited(3), None),
            ("after_call", exited(3), Some("ended with exit status 3")),
            (
                "after_call",
                serde_json::json!({"kind": "signalled", "signal": 11}),
                Some("was ended by signal 11"),
            ),
            (
                "after_call",
                serde_json::json!({"kind": "timed_out"}),
                Some("ran out of time"),
            ),
            (
                "after_call",
                not_started,
                Some("could not run: bad\\u{1b}[2J file"),
            ),
        ];
        for (when, ending, problem) in cases {
            let mut state = working();
            let edit = serde_json::json!({"path": "a.txt", "old_text": "a", "new_text": "b"});
            let hashes = (Some("0"), "1");
            state.take_event(crate::ui::sample::edit_started(
                4,
                "00:01.010",
                "call-1",
                &edit,
                hashes,
            ));

            state.take_event(hook_finished(when, &ending));

            let shown = match state.items.last() {
                Some(Item::Notice { text }) => Some(text.clone()),
                _ => None,
            };
            let wanted = problem.map(|problem| {
                format!(
                    "The hook /home/kim/hooks/format.sh failed after this call: it {problem}. \
                     What it does to files may be missing or half done. The model was told, and \
                     the work goes on."
                )
            });
            assert_eq!(shown, wanted);
        }
    }

    #[test]
    fn what_was_taken_out_of_a_repository_shows_as_a_notice() {
        let mut state = working();
        state.take_event(line(
            5,
            "00:02.000",
            "git_checked",
            serde_json::json!({
                "call_id": "call-1",
                "findings": {"undone": [{"folder": "lib", "names": ["core.pager"]}]}
            }),
        ));
        let Some(Item::Notice { text }) = state.items.last() else {
            panic!("no notice");
        };
        assert!(text.contains("removed new Git settings or hooks: core.pager in lib."));
    }

    #[test]
    fn an_edit_keeps_its_numbered_diff_when_a_hook_changes_the_file_after_it() {
        let folder =
            std::env::temp_dir().join(format!("halter-hooked-edit-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.txt");
        let (before, after) = ("one\ntwo\n", "one\nTWO\n");
        let hash = |text: &str| halter_core::sha256::sha256_hex(text.as_bytes());
        let edit = serde_json::json!({"path": "a.txt", "old_text": "two", "new_text": "TWO"});
        // The screen may hear of the edit's start before or after the file changed.
        for at_the_start in [before, after] {
            let mut state = working();
            state.workspace.clone_from(&folder);
            std::fs::write(&file, at_the_start).unwrap();
            state.take_event(crate::ui::sample::edit_started(
                4,
                "00:01.010",
                "call-1",
                &edit,
                (Some(&hash(before)), &hash(after)),
            ));
            std::fs::write(&file, "ONE\nTWO\n").unwrap();
            state.take_event(crate::ui::sample::call_finished(
                6,
                "00:01.020",
                "call-1",
                "completed",
                "edited a.txt",
                None,
                Some(1),
            ));
            let Some(Item::Edit {
                diff: Some(diff), ..
            }) = state.items.last()
            else {
                panic!("{:?}", state.items);
            };
            let numbers: Vec<_> = diff.rows.iter().map(|row| row.number).collect();
            assert_eq!(numbers, [Some(1), Some(2), Some(2)], "{at_the_start}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_compaction_says_how_much_became_a_digest_and_that_the_users_words_stay() {
        for (calls, bytes, user_messages, text) in [
            (
                87,
                21_600,
                9,
                "Compacted 87 calls into a digest of 5.4K tokens. Your 9 messages are kept word \
                 for word.",
            ),
            (
                1,
                400,
                1,
                "Compacted 1 call into a digest of 100 tokens. Your message is kept word for word.",
            ),
        ] {
            let mut state = working();
            state.take_event(line(
                4,
                "00:02.000",
                "compacted",
                serde_json::json!({
                    "because": "limit", "through_seq": 3, "digest": "d".repeat(bytes),
                    "user_words": "", "shortened": [], "calls": calls,
                    "user_messages": user_messages, "tokens_before": 9, "bytes_removed": 9,
                }),
            ));
            let last = state.items.last();
            assert!(
                matches!(last, Some(Item::Notice { text: said }) if said == text),
                "{last:?}"
            );
        }
    }

    /// The first lines of a session with three compactions, the last one in its second prompt.
    fn long_run(count: usize) -> Vec<Line> {
        include_str!("../../../halter-core/tests/fixtures/long_run_record.jsonl")
            .lines()
            .take(count)
            .map(|line| serde_json::from_str(line).expect("the fixture's lines are record lines"))
            .collect()
    }

    fn shown_again(record: &[Line]) -> State {
        let mut state = State::new();
        state.show_earlier(record);
        state
    }

    /// Two turns of which the newest is so long that the first can leave the model's view.
    fn an_older_turn() -> Vec<Line> {
        let mut lines = long_run(13);
        let Entry::ToolCallFinished { output, .. } = &mut lines[12].entry else {
            panic!("line 12 is the end of a call");
        };
        *output = "x".repeat(90_000);
        lines
    }

    /// The state of a session that is at rest after the lines of `record`.
    fn at_rest_after(record: &[Line]) -> State {
        let mut state = shown_again(record);
        state.cut_off = None;
        state.activity = Activity::Idle;
        state
    }

    #[test]
    fn the_send_key_with_nothing_typed_opens_what_the_model_reads_after_a_compaction() {
        let mut state = shown_again(&long_run(40));
        assert!(state.offers_the_digest());
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        let Some(ScreenAction::ReadText(text)) = state.screen_action.take() else {
            panic!("the digest is not opened: {:?}", state.screen_action);
        };
        let at = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part}: {text}"));
        assert!(at("Digest 1, shortened.") < at("Digest 2."));
        assert!(at("Digest 2.") < at("Digest 3."));
        assert!(at("Digest 3.") < at("What the user wrote, word for word"));

        // Something typed is sent.
        typed(&mut state, "go on");
        assert!(!state.offers_the_digest());
        assert_eq!(
            state.take_key(press(KeyCode::Enter)),
            Some(Action::Send("go on".to_owned()))
        );
        // A second press may have come by accident.
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        assert_eq!(state.screen_action, None);
        state.take_key(press(KeyCode::PageUp));
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::ReadText(_))
        ));
    }

    #[test]
    fn the_digest_is_offered_from_the_compaction_to_the_next_prompt() {
        let record = long_run(40);
        let mut state = State::new();
        let offered: Vec<u64> = record
            .iter()
            .filter(|line| {
                state.take_event(Event::Recorded((*line).clone()));
                state.offers_the_digest()
            })
            .map(|line| line.seq)
            .collect();
        let expected: Vec<u64> = (14..=30).chain(34..=39).collect();
        assert_eq!(offered, expected);

        let mut state = shown_again(&record[..14]);
        assert!(!state.offers_the_digest());
        state.take_key(press(KeyCode::Enter));
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn a_compaction_is_offered_right_after_a_message_was_sent_too() {
        let record = long_run(15);
        let mut state = shown_again(&record[..13]);
        state.cut_off = None;
        typed(&mut state, "and the docs");
        state.take_key(press(KeyCode::Enter));
        state.take_event(Event::Recorded(record[13].clone()));
        assert!(!state.offers_the_digest());
        state.take_event(Event::Recorded(record[14].clone()));
        assert!(state.offers_the_digest());
    }

    #[test]
    fn the_send_key_opens_no_digest_while_a_picture_is_on_its_way() {
        let mut state = shown_again(&long_run(15));
        state.cut_off = None;
        assert!(state.offers_the_digest());
        state.take_key(key(KeyCode::Char('v'), KeyModifiers::CONTROL));
        assert!(!state.offers_the_digest());
        state.take_key(enter());
        assert_eq!(state.screen_action, None);
        assert!(state.note.is_some(), "the message waits for the picture");
    }

    /// Sends `command` as typed, and gives what the session is asked then.
    fn asked_by(state: &mut State, command: &str) -> Option<Action> {
        typed(state, command);
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        state.due()
    }

    #[test]
    fn a_compaction_that_is_asked_for_goes_to_the_session_once() {
        let record = an_older_turn();
        for (command, keep) in [
            ("/compact", None),
            ("/compact the parser", Some("the parser".to_owned())),
        ] {
            let mut state = at_rest_after(&record);
            assert_eq!(asked_by(&mut state, command), Some(Action::Compact(keep)));
            assert_eq!(
                state.note.as_deref(),
                Some("Halter compacts the older turns before the next turn.")
            );
            assert_eq!(state.due(), None);
        }
    }

    #[test]
    fn a_session_with_no_older_turn_is_not_asked_to_compact() {
        for lines in [0, 9, 13] {
            let mut state = at_rest_after(&long_run(lines));
            assert_eq!(asked_by(&mut state, "/compact"), None, "{lines}");
            assert_eq!(
                state.note.as_deref(),
                Some("There is nothing to compact yet, since the newest turns always stay.")
            );
        }
    }

    #[test]
    fn a_compaction_that_waits_is_asked_of_the_same_session_opened_again() {
        let record = an_older_turn();
        let asked = || {
            let mut state = at_rest_after(&record);
            let action = asked_by(&mut state, "/compact the parser");
            assert!(action.is_some());
            (state, action)
        };
        for (replaced_by, stays) in [
            (ReplacedBy::ThisOneWithMore, true),
            (ReplacedBy::ThisOneWithAnotherModel, true),
            (ReplacedBy::NewSession, false),
            (ReplacedBy::EarlierSession, false),
        ] {
            let (mut state, action) = asked();
            state.wait_for(replaced_by);
            let mut next = state.for_the_next_session();
            next.show_again(&record);
            assert_eq!(next.due(), action.filter(|_| stays), "{replaced_by:?}");
        }

        // A turn that started before the session heard of it leaves it to be asked.
        let mut state = at_rest_after(&record);
        typed(&mut state, "/compact");
        state.take_key(press(KeyCode::Enter));
        state.take_event(turn_started(13, "00:05.000"));
        assert_eq!(state.due(), Some(Action::Compact(None)));

        // By the next turn it is done.
        let (mut state, _) = asked();
        let Event::Recorded(turn) = turn_started(13, "00:05.000") else {
            unreachable!("a turn's start is a recorded line");
        };
        state.take_line(turn);
        state.wait_for(ReplacedBy::ThisOneWithMore);
        assert_eq!(state.for_the_next_session().due(), None);
    }

    #[test]
    fn no_compaction_is_asked_of_a_session_that_is_being_left() {
        let mut state = at_rest_after(&an_older_turn());
        state.wait_for(ReplacedBy::ThisOneWithMore);
        assert_eq!(asked_by(&mut state, "/compact"), None);
        state.replaced_by = None;
        state.leaving = true;
        assert_eq!(state.due(), None);
    }

    /// Has `state` run the check `make test` as its lines 3 and 4, and end this way.
    fn check(state: &mut State, status: &str, exit_code: Option<i32>) {
        start_a_check(state);
        state.take_event(line(
            4,
            "00:04.000",
            "check_finished",
            serde_json::json!({
                "status": status, "output": "2 of 9 tests ran", "exit_code": exit_code,
                "duration_ms": 2000, "bytes_left_out": 0,
            }),
        ));
    }

    #[test]
    fn a_step_of_one_of_halters_own_tools_says_what_it_is_about() {
        for (name, input, shown) in [
            (
                PROPOSE_NOTE,
                json!({"text": "Tests need Node 22."}),
                "propose_note Tests need Node 22.",
            ),
            (
                COPY_OUT,
                json!({"from": "report.md", "to": "~/Desktop/report.md"}),
                "copy_out report.md to ~/Desktop/report.md",
            ),
            (
                PUSH,
                json!({"branch": "fix-dates", "force": false}),
                "push fix-dates",
            ),
            (
                PUSH,
                json!({"branch": "fix-dates", "force": true}),
                "push fix-dates with force",
            ),
            (BREW_INSTALL, json!({"formula": "jq"}), "brew_install jq"),
            (
                RUN_OUTSIDE,
                json!({"command": "make deploy"}),
                "make deploy (outside the sandbox)",
            ),
        ] {
            let mut state = working();
            state.take_event(own_call_started(3, "00:02.000", "call_1", (name, &input)));
            let Some(Item::Command { command, label, .. }) = state.items.last() else {
                panic!("a tool call is a step");
            };
            assert_eq!(command, shown);
            assert_eq!(label, shown);
        }
    }

    fn start_a_check(state: &mut State) {
        let fields = serde_json::json!({"command": "make test"});
        state.take_event(line(3, "00:02.000", "check_started", fields));
    }

    #[test]
    fn a_run_of_the_check_is_a_step_with_its_output_and_its_verdict() {
        for (status, exit_code, verdict) in [
            ("completed", Some(0), CheckSaid::Passed),
            ("completed", Some(2), CheckSaid::Failed),
            ("completed", Some(127), CheckSaid::NotRun),
            ("timed_out", None, CheckSaid::NotRun),
        ] {
            let mut state = working();
            check(&mut state, status, exit_code);

            assert_eq!(state.check_said, Some(verdict));
            let Some(Item::Command {
                mark,
                command,
                end: Some(end),
                ..
            }) = state.items.last()
            else {
                panic!("the check is a step: {:?}", state.items);
            };
            assert_eq!((*mark, command.as_str()), (marks::CHECK, "check make test"));
            assert_eq!(end.passed, verdict == CheckSaid::Passed);
            assert_eq!(end.output, "2 of 9 tests ran");
            let layout = Layout {
                view: View::Steps,
                spacing: Spacing::Compact,
                picture_hint: None,
                page_key: None,
            };
            let shown = all_rows(&mut state, layout);
            let copied = shown.copies.last().unwrap();
            assert_eq!(
                (copied.what, copied.text.as_str()),
                ("the check", "make test")
            );
        }
    }

    #[test]
    fn a_check_whose_tests_failed_behind_a_pipe_does_not_say_that_it_passed() {
        for (command, pipefail, output, said) in [
            (
                "pytest | tail",
                false,
                "1 failed in 0.1s",
                CheckSaid::Failed,
            ),
            (
                "pytest | tail",
                false,
                "1 passed in 0.1s",
                CheckSaid::Passed,
            ),
            ("make | tail", false, "", CheckSaid::NotKnown),
            ("make | tail", true, "", CheckSaid::Passed),
            ("cat log | head", false, "", CheckSaid::Passed),
        ] {
            let mut state = working();
            let started = serde_json::json!({"command": command, "pipefail": pipefail});
            state.take_event(line(3, "00:02.000", "check_started", started));
            let ended = serde_json::json!({
                "status": "completed", "output": output, "exit_code": 0, "duration_ms": 2000,
                "bytes_left_out": 0,
            });
            state.take_event(line(4, "00:04.000", "check_finished", ended));

            assert_eq!(state.check_said, Some(said), "{command}: {output}");
        }
    }

    #[test]
    fn a_change_of_who_writes_the_titles_shows_on_the_parts_that_are_there_already() {
        use crate::ui::item_lines::ItemLook;
        use crate::ui::sample::{call_finished, command_started};
        let mut state = working();
        state.take_event(command_started(3, "00:02.000", "c1", "make dates"));
        let output = "exit code 0\n";
        let ended = call_finished(4, "00:03.000", "c1", "completed", output, Some(0), None);
        state.take_event(ended);
        let titled = serde_json::json!({
            "model": "example-model-1", "through_seq": 3, "new_part_from": 3,
            "title": "Correct the month", "so_far": "", "usage": null, "cost_usd": null,
            "failure": null,
        });
        state.take_event(line(5, "00:04.000", "part_titled", titled));
        let look = ItemLook {
            width: 80,
            layout: Layout {
                view: View::Summary,
                spacing: Spacing::Compact,
                picture_hint: None,
                page_key: None,
            },
            theme: crate::ui::theme::DARK,
        };
        let has = |state: &State, title: &str| {
            let now = "2027-01-10T09:00:05Z".parse().unwrap();
            let rows = state.items.printed_lines(state.activity, now, &look);
            rows.iter().any(|row| row.to_string().contains(title))
        };
        assert!(has(&state, "Correct the month"));

        for (titles, title) in [
            (StepTitles::FileNames, "Ran make dates"),
            (StepTitles::Descriptive, "Correct the month"),
        ] {
            let asked = state.run_command(SlashCommand::StepTitles(titles));
            assert_eq!(asked, Some(Action::TitleParts(titles)));
            assert!(has(&state, title), "{title}");
            let kept = Some(ScreenAction::Remember(Setting::StepTitles(titles)));
            assert_eq!(state.screen_action.take(), kept);
        }

        state.run_command(SlashCommand::StepTitles(StepTitles::FileNames));
        let next = state.for_the_next_session();
        assert_eq!(next.step_titles, StepTitles::FileNames);
    }

    #[test]
    fn the_result_of_a_step_comes_from_its_command_and_what_that_printed() {
        use crate::ui::sample::{call_finished, command_started, own_call_started};
        let mut state = working();
        let failed = "exit code 0\n1 failed, 5 passed in 0.1s";
        state.take_event(command_started(3, "00:02.000", "c1", "check pytest | tail"));
        let ended = call_finished(4, "00:03.000", "c1", "completed", failed, Some(0), None);
        state.take_event(ended);
        let Some(Item::Command { end: Some(end), .. }) = state.items.last() else {
            panic!("the command has an end: {:?}", state.items);
        };
        let whole_command = CommandResult::new("check pytest | tail", 0, failed);
        assert_eq!((end.passed, end.result), (false, Some(whole_command)));

        let outside = serde_json::json!({"command": "pytest | tail"});
        let started = own_call_started(5, "00:03.000", "c1", (RUN_OUTSIDE, &outside));
        state.take_event(started);
        let passed = "6 passed in 0.1s";
        let ended = call_finished(6, "00:03.500", "c1", "completed", passed, Some(0), None);
        state.take_event(ended);
        let Some(Item::Command { end: Some(end), .. }) = state.items.last() else {
            panic!("the command has an end: {:?}", state.items);
        };
        assert!(end.passed, "{:?}", end.result);

        state.take_event(command_started(7, "00:04.000", "c2", "pytest"));
        let ended = call_finished(8, "00:05.000", "c2", "timed_out", failed, Some(0), None);
        state.take_event(ended);
        let Some(Item::Command { end: Some(end), .. }) = state.items.last() else {
            panic!("the command has an end: {:?}", state.items);
        };
        assert_eq!((end.passed, end.result), (false, None));
    }

    #[test]
    fn a_check_shows_its_output_as_it_runs() {
        let mut state = working();
        start_a_check(&mut state);

        state.take_event(Event::ToolOutput {
            call_seq: 3,
            text: "test 1 ok".to_owned(),
            bytes_skipped: 0,
        });

        assert!(
            matches!(state.items.last(), Some(Item::Command { live, .. }) if live == "test 1 ok")
        );
    }

    #[test]
    fn a_verdict_holds_until_the_next_run_prompt_or_check() {
        for next in [
            prompt_started(5, "00:05.000", "and the leap years?"),
            line(
                5,
                "00:05.000",
                "check_started",
                serde_json::json!({"command": "make test"}),
            ),
            line(
                5,
                "00:05.000",
                "session_changed",
                serde_json::json!({"check": "off"}),
            ),
        ] {
            let mut state = working();
            check(&mut state, "completed", Some(1));
            state.take_event(turn_started(5, "00:04.500"));
            assert_eq!(state.check_said, Some(CheckSaid::Failed));

            state.take_event(next);

            assert_eq!(state.check_said, None);
        }
    }

    #[test]
    fn a_check_that_nobody_saw_end_is_closed_when_the_session_goes_on() {
        let mut live = working();
        start_a_check(&mut live);
        let mut state = State::new();
        state.show_earlier(&live.lines);

        state.take_event(session_resumed(4, "50:00.000", &serde_json::json!({})));

        assert_eq!(state.check_said, None);
        let Some(Item::Command { end: Some(end), .. }) = state.items.last() else {
            panic!("the check has an end: {:?}", state.items);
        };
        assert_eq!(end.status, ToolStatus::Unknown);
        assert_eq!(end.output, "Halter stopped before the check ended");
    }

    #[test]
    fn slash_check_sets_the_check_and_says_what_it_means() {
        let mut state = working();
        let send = |state: &mut State, text: &str| {
            typed(state, text);
            state.take_key(press(KeyCode::Enter))
        };
        let change = |check| {
            Some(Action::Change(SessionChange {
                check: Some(check),
                ..SessionChange::default()
            }))
        };
        // The first return completes the name, as for each command that takes something after it.
        assert_eq!(send(&mut state, "/check"), None);
        assert_eq!(state.text(), "/check ");
        assert_eq!(send(&mut state, ""), None);
        assert_eq!(
            state.note.as_deref(),
            Some("There is no check. Name one as in /check make test.")
        );

        let make_test = CheckSetting::Command("make test".to_owned());
        assert_eq!(
            send(&mut state, "/check make test"),
            change(make_test.clone())
        );
        let fields = serde_json::json!({"check": {"command": "make test"}});
        state.take_event(line(3, "00:02.000", "session_changed", fields));
        assert!(
            matches!(state.items.last(), Some(Item::Notice { text })
                if text == "The check is make test now. Halter runs it before the next turn and \
                            each time the model says that it is done, so it has to be safe to \
                            repeat."),
            "{:?}",
            state.items.last()
        );

        assert_eq!(send(&mut state, "/check make test"), None, "it is that");
        assert_eq!(
            state.note.as_deref(),
            Some("The check is make test. /check off takes it away.")
        );
        assert_eq!(send(&mut state, "/check off"), change(CheckSetting::Off));
        let fields = serde_json::json!({"check": "off"});
        state.take_event(line(4, "00:03.000", "session_changed", fields));
        assert!(
            matches!(state.items.last(), Some(Item::Notice { text }) if text == "The check is off.")
        );
        assert_eq!(send(&mut state, "/check off"), None, "there is none");
    }

    #[test]
    fn a_guards_message_is_told_in_a_few_words() {
        assert_eq!(
            guard_words(Guard::Check),
            "Sent the output of the check back to the model."
        );
        assert_eq!(
            guard_words(Guard::RunningJobs),
            "Told the model that a job is still running."
        );
        assert_eq!(
            guard_words(Guard::Inspection),
            "Sent the faults that the inspection showed back to the model."
        );
        assert_eq!(
            guard_words(Guard::CutOffReply),
            "The reply was cut off at the output limit. Asked the model to go on."
        );
        assert_eq!(
            guard_words(Guard::EmptyReply),
            "The reply was empty. Asked the model to go on."
        );
        assert_eq!(
            guard_words(Guard::TypedCall),
            "The reply held a tool call written as text, so nothing ran. Asked the model to make \
             the call."
        );
    }

    #[test]
    fn a_running_command_keeps_counting_when_a_job_ends_beside_it() {
        let mut state = State::new();
        let mut events = a_prompt_with_a_command();
        let ended = events.split_off(5).remove(0);
        for event in events {
            state.take_event(event);
        }
        state.take_event(job_cut_off(9, "00:01.500"));
        assert!(state.counting());
        state.take_event(ended);
        assert!(!state.counting());
    }

    #[test]
    fn a_job_is_shown_when_it_starts_and_when_it_ends() {
        let mut state = working();
        state.take_event(line(
            4,
            "00:02.000",
            "job_started",
            serde_json::json!({
                "job": 1, "call_id": "call_1", "command": "npm run dev", "ports": [5173],
                "output_file": "outputs/job-1.txt",
            }),
        ));
        state.take_event(line(
            5,
            "00:09.000",
            "job_ended",
            serde_json::json!({
                "job": 1, "ending": "exited", "exit_code": 1, "ran_ms": 7000, "output_bytes": 9,
            }),
        ));
        let said: Vec<_> = state.items.iter().rev().take(2).collect();
        assert!(
            matches!(
                said.as_slice(),
                [Item::Notice { text: ended }, Item::Notice { text: started }]
                    if started == "Started job 1 at http://localhost:5173: npm run dev"
                        && ended == "Job 1 ended after 7s with exit code 1."
            ),
            "{said:?}"
        );
    }

    #[test]
    fn the_cost_beside_the_box_counts_a_call_for_notes_at_once() {
        let mut state = working();
        state.take_event(line(
            4,
            "00:02.000",
            "notes_written",
            serde_json::json!({
                "model": "example-model-1", "text": "Next: the docs.", "cost_usd": 0.25,
                "usage": {
                    "input_tokens": 100, "cache_read_tokens": 0, "cache_write_tokens": 0,
                    "output_tokens": 10,
                },
                "failure": null,
            }),
        ));
        let cost = state.meter.as_ref().and_then(|row| row.session_cost_usd);
        assert_eq!(cost, Some(0.25));
    }

    #[test]
    fn a_guard_message_shows_as_halters_notice_and_never_as_the_persons_message() {
        let mut state = working();
        state.take_event(line(
            4,
            "00:02.000",
            "guard_message",
            serde_json::json!({"prompt": 1, "guard": "finish_check", "text": "check the work"}),
        ));
        assert!(matches!(
            state.items.last(),
            Some(Item::Notice { text })
                if text == "Asked the model to check its work before it finishes."
        ));
        assert!(
            state
                .waiting
                .iter()
                .all(|message| message.text != "check the work")
        );
    }

    #[test]
    fn a_slash_lists_the_commands_and_enter_runs_the_chosen_one() {
        let mut state = State::new();
        typed(&mut state, "/");
        let (choices, chosen) = state.command_list();
        assert_eq!(choices.len(), 17);
        assert_eq!(chosen, 0);

        for _ in 0..15 {
            state.take_key(press(KeyCode::Down));
        }
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);

        assert_eq!(state.page, Some(Page::Keys));
        assert!(state.writing.is_empty());
        assert!(state.sent.is_empty(), "a command is not sent to Halter");
    }

    #[test]
    fn a_detail_level_from_the_settings_is_kept_for_the_next_session() {
        let mut state = State::new();
        state.run_command(SlashCommand::View(View::Steps));
        assert_eq!(state.view, View::Steps);
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Remember(Setting::View(View::Steps)))
        );
    }

    #[test]
    fn slash_theme_light_draws_in_the_light_theme_and_keeps_it() {
        let mut state = State::new();
        typed(&mut state, "/theme light");
        state.take_key(press(KeyCode::Enter));

        assert_eq!(state.theme, ThemeName::Light);
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Remember(Setting::Theme(ThemeName::Light)))
        );
    }

    #[test]
    fn a_prompt_that_ends_out_of_focus_rings_the_bell_once() {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "fix the dates"));
        state.focus = Focus::Out;

        state.take_event(prompt_ended(2, "00:05.000"));

        assert_eq!(state.screen_action.take(), Some(ScreenAction::Bell));
        state.focus = Focus::In;
        state.take_event(prompt_started(3, "00:06.000", "and the leap years?"));
        state.take_event(prompt_ended(4, "00:09.000"));
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn a_prompt_of_more_than_a_minute_rings_the_bell_when_it_ends() {
        for (ends_at, rings) in [("01:00.900", None), ("01:01.000", Some(ScreenAction::Bell))] {
            let mut state = State::new();
            state.take_event(session_started());
            state.take_event(prompt_started(1, "00:00.000", "fix the dates"));

            state.take_event(prompt_ended(2, ends_at));

            assert_eq!(state.screen_action, rings, "{ends_at}");
        }
    }

    #[test]
    fn new_pages_wait_for_a_key_once_the_user_says_so() {
        let mut state = State::new();
        state.take_event(session_started());
        typed(&mut state, "/open-pages off");
        state.take_key(press(KeyCode::Enter));
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Remember(Setting::OpenPages(OpenPages::Off)))
        );
        assert_eq!(state.appearance().open_pages, OpenPages::Off);
    }

    #[test]
    fn why_a_page_did_not_open_stands_on_the_page_that_is_shown() {
        let mut state = State::new();
        state.take_event(session_started());
        let items = state.items.len();
        state.open_page(Page::Keys);
        state.not_opened("It is gone.".to_owned());
        assert_eq!(state.note.as_deref(), Some("It is gone."));
        // The conversation has all of it, where the next key doesn't clear it.
        assert_eq!(state.items.len(), items + 1);
    }

    #[test]
    fn a_bell_turned_off_never_rings_and_stays_off_for_the_next_session() {
        let mut state = State::new();
        state.take_event(session_started());
        typed(&mut state, "/bell off");
        state.take_key(press(KeyCode::Enter));
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Remember(Setting::Bell(Bell::Off)))
        );
        assert_eq!(state.appearance().bell, Bell::Off);

        state.focus = Focus::Out;
        state.take_event(prompt_started(1, "00:00.000", "fix the dates"));
        state.take_event(prompt_ended(2, "05:00.000"));

        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn a_session_opened_again_does_not_ring_for_what_happened_before() {
        let mut live = working();
        live.take_event(prompt_ended(3, "05:00.000"));
        live.take_event(prompt_started(4, "05:01.000", "and the leap years?"));
        stop_a_command(&mut live);
        let mut state = State::new();

        state.show_earlier(&live.lines);

        assert_eq!(state.screen_action, None);
    }

    /// A state whose session answers questions by the setting `when_asked`.
    fn answered_by(when_asked: WhenAsked) -> State {
        let mut state = working();
        let mut boundary = os_boundary();
        boundary.when_asked = Some(when_asked);
        state.boundary = Some(boundary);
        state
    }

    #[test]
    fn a_question_rings_the_bell_only_when_the_user_has_to_answer_it() {
        for (when_asked, rings) in [
            (WhenAsked::Ask, Some(ScreenAction::Bell)),
            (WhenAsked::Review, None),
            (WhenAsked::Allow, None),
            (WhenAsked::Bypass, None),
            (WhenAsked::Refuse, None),
            (WhenAsked::Wait, None),
        ] {
            let mut state = answered_by(when_asked);
            stop_a_command(&mut state);
            assert_eq!(state.screen_action, rings, "{when_asked:?}");
        }
        // The reviewer is asked about commands only.
        for question in [
            serde_json::json!({"kind": "hosts", "hosts": ["metrics.example.org"]}),
            serde_json::json!({
                "kind": "tool_call", "name": "web_fetch", "findings": [{"finding": "tool_asks"}]
            }),
        ] {
            let mut state = answered_by(WhenAsked::Review);
            let fields = serde_json::json!({
                "call_id": "call_7", "input_sha256": "a".repeat(64), "question": question
            });
            state.take_event(line(3, "00:02.000", "approval_requested", fields));
            assert_eq!(state.screen_action, Some(ScreenAction::Bell), "{question}");
        }
    }

    #[test]
    fn a_call_that_goes_on_without_an_answer_closes_its_own_question_only() {
        let started = |call_id: &str| {
            let fields = serde_json::json!({
                "call_id": call_id, "name": "shell", "input": {"command": "ls"}
            });
            line(9, "00:04.000", "tool_call_started", fields)
        };
        let mut state = answered_by(WhenAsked::Ask);
        stop_a_command(&mut state);
        state.take_event(started("call_other"));
        assert!(state.question.is_some());
        state.take_event(started("call_7"));
        assert!(state.question.is_none());
    }

    #[test]
    fn shift_and_tab_ask_to_switch_the_mode_beside_a_question_too_but_not_on_a_page() {
        let shift_tab = key(KeyCode::BackTab, KeyModifiers::SHIFT);
        let mut state = answered_by(WhenAsked::Ask);
        assert_eq!(state.take_key(shift_tab), None);
        assert_eq!(state.screen_action.take(), Some(ScreenAction::SwitchMode));

        stop_a_command(&mut state);
        state.screen_action = None;
        assert_eq!(state.take_key(shift_tab), None);
        assert_eq!(state.screen_action.take(), Some(ScreenAction::SwitchMode));
        assert!(state.question.is_some(), "the question stays");

        let mut state = answered_by(WhenAsked::Ask);
        state.open_page(Page::Keys);
        state.take_key(shift_tab);
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn no_mode_is_switched_in_a_session_about_to_close() {
        let mut state = answered_by(WhenAsked::Ask);
        state.replaced_by = Some(ReplacedBy::ThisOneWithItsKey);
        state.take_key(key(KeyCode::BackTab, KeyModifiers::SHIFT));
        assert_eq!(state.screen_action, None);
        assert_eq!(
            state.note.as_deref(),
            Some(ReplacedBy::ThisOneWithItsKey.under_way())
        );
    }

    #[test]
    fn who_answers_goes_by_the_last_switch_until_the_session_is_opened_again() {
        let to = |seq, who: &str| {
            let fields = serde_json::json!({"when_asked": who});
            line(seq, "00:01.500", "session_changed", fields)
        };
        let mut state = answered_by(WhenAsked::Ask);
        state.note = Some("Allow mode.".to_owned());
        state.take_event(to(3, "review"));
        assert_eq!(state.note.as_deref(), Some("Allow mode."));
        assert_eq!(state.who_answers_switched(), Some(WhenAsked::Review));
        let mut to_the_reviewer = state;
        stop_a_command(&mut to_the_reviewer);
        assert_eq!(to_the_reviewer.screen_action, None, "the reviewer answers");

        let mut state = answered_by(WhenAsked::Review);
        state.take_event(to(3, "ask"));
        stop_a_command(&mut state);
        assert_eq!(state.screen_action, Some(ScreenAction::Bell));

        state.taken_over(None);
        assert_eq!(state.who_answers_switched(), None);
    }

    fn reviewed(seq: u64, mut answer: serde_json::Value) -> Event {
        answer["call_id"] = "call_7".into();
        answer["profile"] = "reviewer.toml".into();
        answer["model"] = "example-model-2".into();
        answer["usage"] = serde_json::json!({
            "input_tokens": 1, "cache_read_tokens": 0, "cache_write_tokens": 0, "output_tokens": 1
        });
        answer["cost_usd"] = serde_json::Value::Null;
        answer["took_ms"] = 900.into();
        line(seq, "00:03.000", "approval_reviewed", answer)
    }

    #[test]
    fn a_question_the_reviewer_leaves_to_the_user_rings_the_bell() {
        for (answer, rings) in [
            (serde_json::json!({"answer": "deny"}), None),
            (
                serde_json::json!({"answer": "none", "reason": "dropped"}),
                None,
            ),
            (
                serde_json::json!({"answer": "none", "reason": "timed_out"}),
                Some(ScreenAction::Bell),
            ),
        ] {
            let mut state = answered_by(WhenAsked::Review);
            stop_a_command(&mut state);
            state.take_event(reviewed(5, answer.clone()));
            assert_eq!(state.screen_action, rings, "{answer}");
        }

        // After three denials in a row the reviewer is no longer asked.
        let mut state = answered_by(WhenAsked::Review);
        for seq in 3..6 {
            state.take_event(reviewed(seq, serde_json::json!({"answer": "deny"})));
        }
        stop_a_command(&mut state);
        assert_eq!(state.screen_action, Some(ScreenAction::Bell));
    }

    #[test]
    fn tab_completes_a_command_and_then_its_choice() {
        let mut state = State::new();

        typed(&mut state, "/th");
        state.take_key(press(KeyCode::Tab));
        assert_eq!(state.text(), "/theme ");

        typed(&mut state, "d");
        state.take_key(press(KeyCode::Tab));
        assert_eq!(state.text(), "/theme dark");
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn tab_completes_the_chosen_row_and_a_command_that_takes_nothing() {
        let mut state = State::new();
        typed(&mut state, "/theme ");
        state.take_key(press(KeyCode::Down));
        state.take_key(press(KeyCode::Tab));
        assert_eq!(state.text(), "/theme dark");

        let mut state = State::new();
        typed(&mut state, "/he");
        state.take_key(press(KeyCode::Tab));
        assert_eq!(state.text(), "/help");
        assert_eq!(state.page, None);
    }

    #[test]
    fn tab_after_an_unknown_command_leaves_it_written() {
        let mut state = State::new();
        typed(&mut state, "/nothing");
        state.take_key(press(KeyCode::Tab));
        assert_eq!(state.text(), "/nothing");
    }

    #[test]
    fn only_control_y_on_the_status_page_copies_the_meter_command() {
        let mut state = State::new();
        state.take_key(press(KeyCode::Char('?')));
        state.take_key(control('y'));
        assert_eq!(state.screen_action, None);

        let mut state = State::new();
        typed(&mut state, "/status");
        state.take_key(press(KeyCode::Enter));
        state.take_key(press(KeyCode::Char('y')));
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn control_y_on_the_status_page_copies_the_meter_command_not_the_reply() {
        let mut state = State::new();
        typed(&mut state, "/status");
        state.take_key(press(KeyCode::Enter));

        state.take_key(control('y'));

        assert_eq!(state.screen_action, Some(ScreenAction::CopyMeterCommand));
        assert_eq!(state.page, Some(Page::Status));
        assert_eq!(
            state.note.as_deref(),
            Some("Sent the halter meter command to the clipboard.")
        );
    }

    #[test]
    fn slash_theme_auto_matches_the_background_the_terminal_gave() {
        let mut state = State::new();
        state.use_settings(
            Settings {
                theme: Some(ThemeName::Dark),
                ..Settings::default()
            },
            None,
        );
        state.background = Shade::Light;
        assert_eq!(state.colours(), crate::ui::theme::DARK);

        typed(&mut state, "/theme auto");
        state.take_key(press(KeyCode::Enter));

        assert_eq!(state.colours(), crate::ui::theme::LIGHT);
        assert_eq!(state.note, None);
    }

    #[test]
    fn a_theme_the_terminal_cannot_show_is_kept_and_the_note_says_so() {
        let mut state = State::new();
        state.colour_support = ColourSupport::Sixteen;
        typed(&mut state, "/theme light");
        state.take_key(press(KeyCode::Enter));

        assert_eq!(state.theme, ThemeName::Light);
        assert_eq!(state.colours(), crate::ui::theme::TERMINAL);
        assert_eq!(
            state.note.as_deref(),
            Some("Halter will use the light theme on a terminal with more colours.")
        );

        typed(&mut state, "/theme terminal");
        state.take_key(press(KeyCode::Enter));
        assert_eq!(state.note, None);
    }

    #[test]
    fn the_next_view_key_is_not_kept() {
        let mut state = State::new();
        state.take_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));

        assert_eq!(state.view, View::Steps);
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn kept_settings_open_the_session_and_a_problem_with_them_is_noted() {
        let mut state = State::new();

        state.use_settings(
            Settings {
                view: Some(View::Full),
                theme: Some(ThemeName::Light),
                bell: Some(Bell::Off),
                step_titles: None,
                open_pages: Some(OpenPages::Off),
            },
            Some("ui.toml is not TOML".to_owned()),
        );

        state.take_event(session_started());

        assert_eq!(state.view, View::Full);
        assert_eq!(state.theme, ThemeName::Light);
        assert_eq!((state.bell, state.open_pages), (Bell::Off, OpenPages::Off));
        assert_eq!(state.note.as_deref(), Some("ui.toml is not TOML"));

        state.take_event(prompt_started(1, "00:00.000", "fix the dates"));
        assert_eq!(state.note, None);
    }

    #[test]
    fn slash_status_shows_the_status_page_and_esc_closes_it() {
        let mut state = State::new();
        typed(&mut state, "/status");
        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        assert_eq!(state.page, Some(Page::Status));
        assert!(state.writing.is_empty());

        state.take_key(press(KeyCode::Esc));

        assert_eq!(state.page, None);
    }

    #[test]
    fn a_note_that_cannot_be_kept_comes_back_to_the_writing_area() {
        let mut state = State::new();
        typed(&mut state, "/remember The PIN is 4711.");
        state.take_key(press(KeyCode::Enter));
        let text = NoteText::new("The PIN is 4711.").unwrap();
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Notes(NotesAsk::Remember(text.clone())))
        );
        assert!(state.writing.is_empty());

        state.show_notes(made_up_notes());
        state.not_kept(
            text.as_str(),
            "The note was not kept: it holds a credential.",
        );

        assert_eq!(state.page, None);

        assert_eq!(state.text(), "/remember The PIN is 4711.");
        assert_eq!(
            state.note.as_deref(),
            Some("The note was not kept: it holds a credential.")
        );
    }

    #[test]
    fn a_held_key_answers_one_note_and_control_d_still_leaves() {
        let mut state = State::new();
        state.show_notes(made_up_notes());
        let n = press(KeyCode::Char('n'));
        state.take_key_at(n, at("00:01.000"));
        assert!(state.screen_action.take().is_some());
        let mut left = made_up_notes();
        left.remove(0);
        state.show_notes(left);

        state.take_key_at(n, at("00:01.000"));

        assert_eq!(state.screen_action, None);
        assert_eq!(
            state.take_key_at(control('d'), at("00:01.000")),
            Some(Action::Quit)
        );
        assert_eq!(state.page, None);
    }

    #[test]
    fn up_and_down_stay_within_the_list_and_typing_starts_it_again_from_the_top() {
        let mut state = State::new();
        typed(&mut state, "/");
        state.take_key(press(KeyCode::Up));
        assert_eq!(state.command_list().1, 0);
        for _ in 0..17 {
            state.take_key(press(KeyCode::Down));
        }
        assert_eq!(state.command_list().1, 16);

        typed(&mut state, "v");

        assert_eq!(state.command_list().1, 0);
    }

    #[test]
    fn enter_on_a_command_that_takes_a_choice_lists_its_choices() {
        let mut state = State::new();
        typed(&mut state, "/th");
        state.take_key(press(KeyCode::Enter));
        assert_eq!(state.text(), "/theme ");
        let (listed, _) = state.command_list();
        let labels: Vec<&str> = listed.iter().map(|c| c.label.as_ref()).collect();
        assert_eq!(labels, ["auto", "dark", "light", "terminal"]);

        state.take_key(press(KeyCode::Down));
        state.take_key(press(KeyCode::Down));
        state.take_key(press(KeyCode::Enter));

        assert_eq!(state.theme, ThemeName::Light);
        assert!(state.writing.is_empty());
    }

    #[test]
    fn a_command_typed_in_full_runs_with_its_choice() {
        let mut state = State::new();
        typed(&mut state, "/bell off");
        state.take_key(press(KeyCode::Enter));
        assert_eq!(state.bell, Bell::Off);
    }

    #[test]
    fn slash_quit_quits_even_while_halter_works() {
        let mut state = working();
        typed(&mut state, "/q");

        assert_eq!(state.take_key(press(KeyCode::Enter)), Some(Action::Quit));
    }

    #[test]
    fn a_wrong_command_stays_written_with_a_note_on_why() {
        let mut state = State::new();
        typed(&mut state, "/usr/bin is missing");

        assert_eq!(state.take_key(press(KeyCode::Enter)), None);
        assert_eq!(state.text(), "/usr/bin is missing");
        assert_eq!(
            state.note.as_deref(),
            Some("/usr/bin is not a command. To send it as text, type a space before it.")
        );
    }

    #[test]
    fn a_space_before_the_slash_sends_the_text_as_words() {
        let mut state = State::new();
        typed(&mut state, " /usr/bin is missing");

        assert_eq!(
            state.take_key(press(KeyCode::Enter)),
            Some(Action::Send(" /usr/bin is missing".to_owned()))
        );
    }

    #[test]
    fn esc_clears_a_command_and_leaves_the_run_going() {
        let mut state = working();
        typed(&mut state, "/vi");

        assert_eq!(state.take_key(press(KeyCode::Esc)), None);

        assert!(state.writing.is_empty());
        assert!(!state.stop_armed);
    }

    #[test]
    fn up_goes_to_earlier_prompts_again_once_the_command_is_gone() {
        let mut state = State::new();
        typed(&mut state, "first");
        state.take_key(press(KeyCode::Enter));
        state.take_event(prompt_ended(4, "00:01.000"));
        typed(&mut state, "/");
        state.take_key(press(KeyCode::Up));
        assert_eq!(state.text(), "/");

        state.take_key(press(KeyCode::Esc));
        state.take_key(press(KeyCode::Up));

        assert_eq!(state.text(), "first");
    }

    #[test]
    fn a_question_mark_shows_the_key_list_only_when_nothing_is_written() {
        let mut state = State::new();
        typed(&mut state, "why");
        typed(&mut state, "?");
        assert_eq!(state.page, None);
        assert_eq!(state.text(), "why?");

        state.take_key(control('c'));
        typed(&mut state, "?");

        assert_eq!(state.page, Some(Page::Keys));
        assert!(state.writing.is_empty());
    }

    #[test]
    fn the_key_list_takes_no_typing_and_esc_closes_it() {
        let mut state = State::new();
        typed(&mut state, "?");
        typed(&mut state, "abc");
        assert_eq!(state.page, Some(Page::Keys));
        assert!(state.writing.is_empty());

        state.take_key(press(KeyCode::Esc));

        assert_eq!(state.page, None);
    }

    #[test]
    fn control_c_over_the_key_list_closes_it_and_stops_the_run() {
        let mut state = working();
        typed(&mut state, "?");

        assert_eq!(state.take_key(control('c')), Some(Action::Cancel));
        assert_eq!(state.page, None);
    }

    #[test]
    fn shift_enter_in_a_command_starts_a_new_line_instead_of_running_it() {
        let mut state = State::new();
        typed(&mut state, "/quit");

        assert_eq!(
            state.take_key(key(KeyCode::Enter, KeyModifiers::SHIFT)),
            None
        );
        assert_eq!(state.text(), "/quit\n");
    }

    #[test]
    fn the_wheel_and_the_arrows_scroll_the_key_list() {
        let mut state = State::new();
        typed(&mut state, "?");
        state.take_key(press(KeyCode::Down));
        state.take_key(press(KeyCode::PageDown));
        assert_eq!(state.page_top, 11);
        state.take_mouse(
            MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            },
            Timestamp::UNIX_EPOCH,
        );
        assert_eq!(state.page_top, 11 - WHEEL_ROWS);
        state.take_key(press(KeyCode::Up));
        assert_eq!(state.page_top, 10 - WHEEL_ROWS);
        state.take_key(press(KeyCode::PageUp));
        assert_eq!(state.page_top, 0);
        state.take_mouse(
            MouseEvent {
                kind: MouseEventKind::ScrollDown,
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            },
            Timestamp::UNIX_EPOCH,
        );
        assert_eq!(state.page_top, WHEEL_ROWS);

        state.take_key(press(KeyCode::Esc));
        typed(&mut state, "?");

        assert_eq!(state.page_top, 0);
    }

    #[test]
    fn a_copy_that_reached_no_clipboard_says_so() {
        let mut state = State::new();
        for copied in [Copied::ToTheClipboard, Copied::ToTheTerminal] {
            state.note = Some("Sent the latest reply to the clipboard.".to_owned());
            state.take_copied(copied);
            assert_eq!(
                state.note.as_deref(),
                Some("Sent the latest reply to the clipboard.")
            );
        }

        state.take_copied(Copied::Nowhere);

        assert_eq!(state.note.as_deref(), Some(NOT_COPIED));
    }

    /// A state whose running prompt has a shell call the gate stopped, drawn at 00:02.000.
    fn questioned() -> State {
        let mut state = asked();
        let question = state.question.as_mut().unwrap();
        question.shown_at = Some(at("00:02.000"));
        question.seen_all = true;
        state
    }

    /// A state whose running prompt has a shell call the gate stopped, not drawn yet.
    fn asked() -> State {
        let mut state = working();
        stop_a_command(&mut state);
        state
    }

    /// Takes in a reply with a shell call and the gate's question about it.
    fn stop_a_command(state: &mut State) {
        let input = serde_json::json!({"command": "terraform destroy -auto-approve"});
        stop_a_call(state, "shell", input);
    }

    /// Takes in a reply with this call to `tool`, which starts a command, and the gate's question
    /// about it.
    fn stop_a_call(state: &mut State, tool: &str, input: serde_json::Value) {
        let next = state.lines.len() as u64;
        state.take_event(crate::ui::sample::reply_with_calls(
            next,
            "00:01.000",
            "",
            &[("call_7", tool, input)],
        ));
        state.take_event(line(
            next + 1,
            "00:02.000",
            "approval_requested",
            serde_json::json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {
                    "kind": "command",
                    "findings": [{"finding": "listed", "effect": "infrastructure_teardown", "words": ["terraform", "destroy"]}],
                    "script_files": []
                }
            }),
        ));
    }

    fn at(time: &str) -> Timestamp {
        format!("2027-01-10T09:{time}Z").parse().unwrap()
    }

    #[test]
    fn a_question_about_the_start_of_a_job_names_the_ports_that_it_serves() {
        let mut state = working();
        let start = serde_json::json!({
            "action": "start", "command": "make deploy", "ports": [5173, 6006]
        });
        stop_a_call(&mut state, "job", start);

        let question = state.question.as_ref().unwrap();
        assert_eq!(question.command, "make deploy");
        assert!(
            question.reach.ends_with("on ports 5173 and 6006."),
            "{}",
            question.reach
        );
    }

    #[test]
    fn a_question_about_a_command_says_that_jobs_are_paused_until_none_runs() {
        let mut state = working();
        for job in [1, 2] {
            let started = serde_json::json!({
                "job": job, "call_id": "call_1", "command": "npm run dev", "ports": [],
                "output_file": format!("outputs/job-{job}.txt"),
            });
            state.take_event(line(job + 1, "00:00.500", "job_started", started));
        }
        stop_a_call(
            &mut state,
            "shell",
            serde_json::json!({"command": "make deploy"}),
        );
        let says = "Your background jobs are paused while this question is open.";
        let reach = |state: &State| state.question.as_ref().unwrap().reach.clone();
        let without = reach(&state).replace(&format!(" {says}"), "");
        assert!(reach(&state).ends_with(says), "{}", reach(&state));

        let ended = |job: u64| {
            let fields = serde_json::json!({
                "job": job, "ending": "exited", "exit_code": 1, "ran_ms": 7000, "output_bytes": 9,
            });
            line(8 + job, "00:09.000", "job_ended", fields)
        };
        state.take_event(ended(1));
        assert!(reach(&state).ends_with(says), "{}", reach(&state));
        state.take_event(ended(2));
        assert_eq!(reach(&state), without);
    }

    #[test]
    fn a_question_about_a_call_shows_every_argument_also_one_named_command() {
        let mut state = working();
        let input = serde_json::json!({"command": "restart", "host": "web-1"});
        state.take_event(crate::ui::sample::reply_with_calls(
            3,
            "00:01.000",
            "",
            &[("call_7", "ops__run", input)],
        ));
        state.take_event(line(
            4,
            "00:02.000",
            "approval_requested",
            serde_json::json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {
                    "kind": "tool_call",
                    "name": "ops__run",
                    "server": {"name": "ops", "tool": "run"},
                    "findings": [{"finding": "tool_asks"}]
                }
            }),
        ));

        let question = state.question.as_ref().unwrap();
        assert_eq!(question.asking, Asking::ToolCall);
        assert_eq!(question.first_line, "ops wants to run run:");
        assert_eq!(question.command, "command   restart\nhost      web-1");
    }

    /// A state with the open question about `call_7`, a call to the web tool `name` with `input`,
    /// asked for `finding` and shown whole at 00:02.000.
    fn asked_about_the_web(name: &str, input: serde_json::Value, finding: &str) -> State {
        let mut state = working();
        state.take_event(crate::ui::sample::reply_with_calls(
            3,
            "00:01.000",
            "",
            &[("call_7", name, input)],
        ));
        state.take_event(line(
            4,
            "00:02.000",
            "approval_requested",
            serde_json::json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {
                    "kind": "tool_call", "name": name, "findings": [{"finding": finding}]
                }
            }),
        ));
        assert_eq!(state.screen_action.take(), Some(ScreenAction::Bell));
        let question = state.question.as_mut().unwrap();
        question.shown_at = Some(at("00:02.000"));
        question.seen_all = true;
        state
    }

    fn asked_about_the_search() -> State {
        let input = serde_json::json!({"query": "rust 1.100 release notes"});
        asked_about_the_web("web_search", input, "search_not_chosen")
    }

    #[test]
    fn an_answer_about_the_search_is_kept_for_new_sessions() {
        for (pressed, allowed, decision) in [
            ('y', true, Decision::Allowed),
            ('n', false, Decision::Refused),
        ] {
            let mut state = asked_about_the_search();
            let action = state.take_key_at(
                key(KeyCode::Char(pressed), KeyModifiers::NONE),
                at("00:05.000"),
            );
            assert_eq!(
                action,
                Some(Action::Decide {
                    call_id: "call_7".to_owned(),
                    decision
                })
            );
            assert_eq!(
                state.screen_action,
                Some(ScreenAction::KeepAnswer(PolicyChange::Search(allowed)))
            );
        }
    }

    #[test]
    fn stopping_a_prompt_at_the_question_about_the_search_keeps_no_answer() {
        let mut state = asked_about_the_search();
        state.take_event(line(
            5,
            "00:06.000",
            "approval_decided",
            serde_json::json!({
                "call_id": "call_7", "decision": "refused", "decided_by": "cancel",
                "waited_ms": 4000
            }),
        ));
        assert_eq!(state.question, None);
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn an_answer_about_one_address_is_kept_nowhere() {
        let input = serde_json::json!({"address": "https://docs.example/"});
        let mut state = asked_about_the_web("web_fetch", input, "address_not_given");
        let action =
            state.take_key_at(key(KeyCode::Char('y'), KeyModifiers::NONE), at("00:05.000"));
        assert!(action.is_some());
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn a_question_about_the_second_of_two_calls_with_one_id_shows_that_one() {
        let mut state = working();
        let call = |command: &str| ("call_0", "shell", serde_json::json!({"command": command}));
        let calls = [call("git status"), call("git push --force")];
        state.take_event(crate::ui::sample::reply_with_calls(
            3,
            "00:01.000",
            "",
            &calls,
        ));
        state.take_event(line(
            4,
            "00:02.000",
            "tool_call_finished",
            serde_json::json!({
                "call_id": "call_0", "status": "completed", "output": "", "exit_code": 0,
                "duration_ms": 5, "bytes_left_out": 0
            }),
        ));
        state.take_event(line(
            5,
            "00:03.000",
            "approval_requested",
            serde_json::json!({
                "call_id": "call_0",
                "input_sha256": "a".repeat(64),
                "question": {
                    "kind": "command",
                    "findings": [{"finding": "ask_rule", "words": ["git"], "from": "policy.toml"}],
                    "script_files": []
                }
            }),
        ));

        assert_eq!(state.question.unwrap().command, "git push --force");
    }

    #[test]
    fn a_stopped_command_shows_its_question_with_the_command_and_why() {
        let state = questioned();

        let question = state.question.as_ref().unwrap();
        assert_eq!(question.call_id, "call_7");
        assert_eq!(question.command, "terraform destroy -auto-approve");
        assert!(
            question.finding.contains("terraform destroy"),
            "{}",
            question.finding
        );
    }

    #[test]
    fn y_runs_the_command_once_and_n_does_not_run_it() {
        for (letter, decision) in [
            ('y', Decision::Allowed),
            ('Y', Decision::Allowed),
            ('n', Decision::Refused),
            ('N', Decision::Refused),
        ] {
            let mut state = questioned();

            let action = state.take_key_at(press(KeyCode::Char(letter)), at("00:03.000"));

            assert_eq!(
                action,
                Some(Action::Decide {
                    call_id: "call_7".to_owned(),
                    decision
                })
            );
            assert_eq!(state.question, None);
        }
    }

    #[test]
    fn keys_pressed_just_after_the_question_appears_are_dropped() {
        let mut state = questioned();

        assert_eq!(
            state.take_key_at(press(KeyCode::Char('y')), at("00:02.499")),
            None
        );
        assert!(state.question.is_some());
        assert_eq!(
            state.take_key_at(press(KeyCode::Char('y')), at("00:02.500")),
            Some(Action::Decide {
                call_id: "call_7".to_owned(),
                decision: Decision::Allowed
            })
        );
    }

    #[test]
    fn y_does_nothing_until_the_whole_command_has_been_shown_but_n_refuses_at_once() {
        let mut state = questioned();
        state.question.as_mut().unwrap().seen_all = false;

        assert_eq!(
            state.take_key_at(press(KeyCode::Char('y')), at("00:03.000")),
            None
        );
        assert_eq!(
            state.take_key_at(press(KeyCode::Char('n')), at("00:03.000")),
            Some(Action::Decide {
                call_id: "call_7".to_owned(),
                decision: Decision::Refused
            })
        );
    }

    #[test]
    fn keys_before_the_question_is_drawn_are_dropped_however_late() {
        let mut state = asked();

        assert_eq!(
            state.take_key_at(press(KeyCode::Char('y')), at("00:59.000")),
            None
        );
        assert!(state.question.is_some());
    }

    #[test]
    fn a_question_closes_an_open_page_so_the_keys_go_to_what_is_shown() {
        let mut state = working();
        state.take_key(press(KeyCode::Char('?')));
        assert!(state.page.is_some());

        stop_a_command(&mut state);

        assert_eq!(state.page, None);
        assert!(state.question.is_some());
    }

    #[test]
    fn enter_and_other_keys_leave_the_question_open_and_the_writing_as_it_was() {
        let mut state = working();
        typed(&mut state, "next");
        let mut state = {
            let mut asked = questioned();
            asked.writing = state.writing.clone();
            asked
        };

        for key in [
            press(KeyCode::Enter),
            press(KeyCode::Char('x')),
            press(KeyCode::Char('c')),
            press(KeyCode::Backspace),
            control('y'),
            control('n'),
            control('d'),
        ] {
            assert_eq!(state.take_key_at(key, at("00:03.000")), None);
        }
        state.take_paste("y");

        assert!(state.question.is_some());
        assert_eq!(state.writing.lines(), ["next"]);
    }

    #[test]
    fn v_shows_the_script_files_in_the_pager_and_leaves_the_question_open() {
        let mut state = questioned();
        assert_eq!(state.screen_action.take(), Some(ScreenAction::Bell));
        assert_eq!(
            state.take_key_at(press(KeyCode::Char('v')), at("00:03.000")),
            None
        );
        // A command that runs no script file has nothing to show.
        assert_eq!(state.screen_action, None);

        let file = ScriptFile {
            path: "deploy.sh".to_owned(),
            size: 13,
            sha256: "9".repeat(64),
            changed_in_session: true,
        };
        state.question.as_mut().unwrap().files = vec![file.clone()];
        assert_eq!(state.take_key_at(control('v'), at("00:03.000")), None);
        assert_eq!(state.screen_action, None);
        assert_eq!(
            state.take_key_at(press(KeyCode::Char('v')), at("00:03.000")),
            None
        );
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::ReadScripts(vec![file]))
        );
        assert!(state.question.is_some());
    }

    #[test]
    fn escape_twice_or_control_c_stops_the_prompt_while_the_question_is_open() {
        let mut state = questioned();
        assert_eq!(
            state.take_key_at(press(KeyCode::Esc), at("00:03.000")),
            None
        );
        assert_eq!(
            state.take_key_at(press(KeyCode::Esc), at("00:03.000")),
            Some(Action::Cancel)
        );

        let mut state = questioned();
        assert_eq!(
            state.take_key_at(control('c'), at("00:03.000")),
            Some(Action::Cancel)
        );
    }

    #[test]
    fn up_and_down_move_the_command_rows_and_stop_at_the_top() {
        let mut state = questioned();

        state.take_key_at(press(KeyCode::Up), at("00:03.000"));
        assert_eq!(state.question.as_ref().unwrap().command_top, 0);
        state.take_key_at(press(KeyCode::Down), at("00:03.000"));
        state.take_key_at(press(KeyCode::Down), at("00:03.000"));
        state.take_key_at(press(KeyCode::Up), at("00:03.000"));

        assert_eq!(state.question.as_ref().unwrap().command_top, 1);
    }

    #[test]
    fn an_answer_in_the_record_closes_the_question() {
        let mut state = questioned();

        state.take_event(line(
            5,
            "00:04.000",
            "approval_decided",
            serde_json::json!({
                "call_id": "call_7",
                "decision": "refused",
                "decided_by": "cancel",
                "waited_ms": 2000
            }),
        ));

        assert_eq!(state.question, None);
        assert_eq!(
            state.take_key_at(press(KeyCode::Char('y')), at("00:05.000")),
            None
        );
    }

    /// A boundary in the sandbox that lets commands reach no host.
    fn os_boundary() -> Boundary {
        serde_json::from_value(serde_json::json!({
            "sandbox": "os",
            "sandbox_tool": null,
            "writable": [],
            "protected": [],
            "hidden": [],
            "allowed_hosts": [],
            "loopback": false,
            "rules": [],
            "policy_files": [],
            "environment": {"passed": [], "held_back": [], "granted": []}
        }))
        .unwrap()
    }

    #[test]
    fn y_allows_the_hosts_a_question_names() {
        let mut state = working();
        state.boundary = Some(os_boundary());

        state.take_event(line(
            3,
            "00:02.000",
            "approval_requested",
            serde_json::json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {"kind": "hosts", "hosts": ["metrics.example.org"]}
            }),
        ));
        let question = state.question.as_mut().unwrap();
        assert_eq!(question.asking, Asking::Hosts);
        question.shown_at = Some(at("00:02.000"));
        question.seen_all = true;

        assert_eq!(
            state.take_key_at(press(KeyCode::Char('y')), at("00:03.000")),
            Some(Action::Decide {
                call_id: "call_7".to_owned(),
                decision: Decision::Allowed,
            })
        );
    }

    #[test]
    fn s_opens_the_folder_of_a_copy_only_where_the_question_offers_it() {
        for (opens, seen_all) in [(true, true), (true, false), (false, true)] {
            let mut finding = serde_json::json!({"finding": "copies_out"});
            if opens {
                finding["opens"] = "/home/user/Desktop".into();
            }
            let mut state = working();
            state.take_event(line(
                3,
                "00:02.000",
                "approval_requested",
                serde_json::json!({
                    "call_id": "call_7",
                    "input_sha256": "a".repeat(64),
                    "question": {"kind": "tool_call", "name": "copy_out", "findings": [finding]}
                }),
            ));
            state.calls = Vec::new();
            let question = state.question.as_mut().unwrap();
            question.opens = opens.then(|| "/home/user/Desktop".to_owned());
            question.shown_at = Some(at("00:02.000"));
            question.seen_all = seen_all;

            let control_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
            assert_eq!(state.take_key_at(control_s, at("00:03.000")), None);
            assert!(state.question.is_some());
            let answers = opens && seen_all;
            assert_eq!(
                state.take_key_at(press(KeyCode::Char('s')), at("00:03.000")),
                answers.then(|| Action::CopyAndOpen {
                    call_id: "call_7".to_owned(),
                    folder: "/home/user/Desktop".to_owned(),
                })
            );
            assert_eq!(state.question.is_none(), answers);
        }
    }

    #[test]
    fn a_folder_the_user_opened_is_named_in_later_questions() {
        let mut state = working();
        state.boundary = Some(os_boundary());
        let asked = |question: serde_json::Value| {
            serde_json::json!({
                "call_id": "call_7", "input_sha256": "a".repeat(64), "question": question
            })
        };
        let folder = asked(serde_json::json!({"kind": "folder", "folder": "/home/user/Desktop"}));
        state.take_event(line(3, "00:02.000", "approval_requested", folder));
        let decided = serde_json::json!({
            "call_id": "call_7", "decision": "allowed", "decided_by": "person", "waited_ms": 5
        });
        state.take_event(line(4, "00:03.000", "approval_decided", decided));
        let findings = serde_json::json!([]);
        let command = serde_json::json!({
            "kind": "command", "findings": findings, "script_files": []
        });
        state.take_event(line(5, "00:04.000", "approval_requested", asked(command)));
        let reach = &state.question.as_ref().unwrap().reach;
        assert!(reach.contains("/home/user/Desktop"), "{reach}");
    }

    #[test]
    fn n_keeps_the_hosts_a_question_names_refused() {
        let mut state = working();
        state.boundary = Some(os_boundary());
        state.take_event(line(
            3,
            "00:02.000",
            "approval_requested",
            serde_json::json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {"kind": "hosts", "hosts": ["metrics.example.org"]}
            }),
        ));
        state.question.as_mut().unwrap().shown_at = Some(at("00:02.000"));

        assert_eq!(
            state.take_key_at(press(KeyCode::Char('n')), at("00:03.000")),
            Some(Action::Decide {
                call_id: "call_7".to_owned(),
                decision: Decision::Refused,
            })
        );
    }
    /// The recorded lines of a session, from the events that carry them.
    fn record(events: Vec<Event>) -> Vec<Line> {
        events
            .into_iter()
            .map(|event| match event {
                Event::Recorded(line) => line,
                Event::MessageDelta { .. }
                | Event::ModelProgress(_)
                | Event::ToolOutput { .. }
                | Event::CheckpointProgress(_)
                | Event::CheckpointStore(_)
                | Event::WorkspaceCopy(_)
                | Event::RewindPreview { .. }
                | Event::RewindDifferences { .. }
                | Event::Changes(_)
                | Event::NotesDone
                | Event::HelperProgress { .. }
                | Event::InspectionDone(_)
                | Event::RewindRefused { .. } => {
                    unreachable!("the made-up events are recorded lines")
                }
            })
            .collect()
    }

    /// A session opened again on `events`, the lines of its record.
    fn opened_again(events: Vec<Event>) -> State {
        let mut state = State::new();
        state.show_earlier(&record(events));
        state
    }

    /// A finished prompt that ran a command.
    fn a_prompt_with_a_command() -> Vec<Event> {
        let command = serde_json::json!({"command": "python3 tests/test_dates.py"});
        let mut events = vec![
            session_started(),
            prompt_started(1, "00:00.000", "fix the failing date test"),
            turn_started(2, "00:00.010"),
            crate::ui::sample::reply_with_calls(
                3,
                "00:01.000",
                "I'll run it.",
                &[("call_1", "shell", command)],
            ),
            crate::ui::sample::command_started(
                4,
                "00:01.010",
                "call_1",
                "python3 tests/test_dates.py",
            ),
            crate::ui::sample::call_finished(
                5,
                "00:02.000",
                "call_1",
                "completed",
                "exit code 0\nok",
                Some(0),
                Some(990),
            ),
            turn_started(6, "00:02.010"),
            reply(7, "00:03.000", "It passes.", 3000),
        ];
        let used = session_totals(&record(events.clone()));
        let Event::Recorded(mut end) = prompt_ended(8, "00:42.000") else {
            unreachable!("prompt_ended gives a recorded line");
        };
        if let Entry::PromptEnded { session_totals, .. } = &mut end.entry {
            *session_totals = used;
        }
        events.push(Event::Recorded(end));
        events
    }

    /// The first `count` lines of that prompt, so it is cut off there.
    fn cut_after(count: usize) -> State {
        let mut events = a_prompt_with_a_command();
        events.truncate(count);
        opened_again(events)
    }

    fn job_cut_off(seq: u64, at: &str) -> Event {
        let fields = serde_json::json!({
            "job": 1, "ending": "cut_off", "ran_ms": null, "output_bytes": null,
        });
        line(seq, at, "job_ended", fields)
    }

    fn session_resumed(seq: u64, at: &str, more: &Value) -> Event {
        let mut fields = serde_json::json!({
            "halter": {"version": "0.1.0", "commit": "unknown", "dirty": false},
            "bytes_cut": 0,
            "calls_in_doubt": [],
            "limits": {"max_turns": 400, "max_seconds": 7200, "max_cost_usd": null}
        });
        for (name, value) in more.as_object().expect("the fields are an object") {
            fields[name] = value.clone();
        }
        line(seq, at, "session_resumed", fields)
    }

    #[test]
    fn the_meter_counts_a_helper_as_soon_as_it_ends() {
        let record = include_str!("../../../halter-core/tests/fixtures/helper_record.jsonl");
        let lines: Vec<Line> = record
            .lines()
            .map(|text| serde_json::from_str(text).expect("the fixture is valid"))
            .collect();
        let mut state = State::new();
        for line in lines {
            let ended = matches!(line.entry, Entry::HelperEnded { .. });
            state.take_event(Event::Recorded(line));
            if ended {
                assert_eq!(state.meter, meter_now(&state.lines));
                assert_eq!(
                    state.meter.as_ref().map(|row| row.outcome),
                    Some(CallOutcome::Helper)
                );
            }
        }
    }

    #[test]
    fn a_title_that_comes_after_the_prompt_counts_in_the_totals_of_the_session() {
        let mut state = State::new();
        for event in a_prompt_with_a_command() {
            state.take_event(event);
        }
        let before = state.session_totals.expect("the prompt has ended");
        let titled = json!({
            "model": "example-model-1", "through_seq": 4, "title": "Correct the month",
            "so_far": "", "cost_usd": 0.25, "failure": null,
            "usage": {"input_tokens": 900, "output_tokens": 20, "cache_read_tokens": 0,
                "cache_write_tokens": 0},
        });
        state.take_event(line(9, "00:44.000", "part_titled", titled));
        let after = state.session_totals.unwrap();
        assert_eq!(after.usage.input_tokens, before.usage.input_tokens + 900);
        let cost = |totals: Totals| totals.cost_usd.unwrap_or_default();
        assert!(
            (cost(after) - cost(before) - 0.25).abs() < 1e-9,
            "{after:?}"
        );
    }

    #[test]
    fn a_session_opened_again_shows_what_it_showed_while_it_ran() {
        let mut live = State::new();
        for event in a_prompt_with_a_command() {
            live.take_event(event);
        }

        let mut state = opened_again(a_prompt_with_a_command());

        assert_eq!(state.items, live.items);
        assert_eq!(state.meter, live.meter);
        assert!(state.cache_use.is_some());
        assert_eq!(state.cache_use, live.cache_use);
        assert_eq!(state.meter_rows().len(), 2);
        assert_eq!(state.session_totals, live.session_totals);
        assert_eq!(state.activity, Activity::Idle);
        assert_eq!(state.waiting, []);
        assert_eq!(state.take_key(press(KeyCode::Up)), None);
        assert_eq!(state.text(), "fix the failing date test");
    }

    /// The line that changes the model to one with `id`, no prices and a window of 20,000 tokens.
    fn model_changed(seq: u64, at: &str, id: &str) -> Event {
        let Event::Recorded(first) = session_started() else {
            unreachable!("the session starts with a line");
        };
        let mut profile = json!(first)["profile"].clone();
        profile["model"]["id"] = json!(id);
        profile["model"]["window_tokens"] = json!(20_000);
        profile["price_usd_per_million_tokens"] = json!(null);
        let change = json!({"sha256": "a".repeat(64), "settings": profile});
        line(seq, at, "session_changed", json!({"profile": change}))
    }

    /// A model whose provider drops an unused cache after five minutes.
    fn five_minute_model() -> ModelFacts {
        ModelFacts {
            id: "example-model-1".to_owned(),
            window_known: false,
            prices: None,
            reads_pictures: None,
            cache_life: Some(CacheLife::Exactly(Duration::from_mins(5))),
        }
    }

    #[test]
    fn the_cache_time_is_told_only_while_the_session_waits_for_the_user() {
        let model = five_minute_model();
        let told = |state: &State| {
            let time = state.cache_time(&model, at("01:30.000"));
            time.map(CacheTime::words)
        };
        let mut state = State::new();
        state.take_event(session_started());
        assert_eq!(told(&state), None);
        state.take_event(prompt_started(1, "00:00.000", "fix the failing date test"));
        state.take_event(turn_started(2, "00:00.000"));
        state.take_event(reply(3, "00:04.000", "It passes.", 3000));
        assert_eq!(told(&state), None);
        state.take_event(prompt_ended(4, "00:42.000"));
        assert_eq!(told(&state).as_deref(), Some("3m left"));

        let again = opened_again(state.lines.iter().cloned().map(Event::Recorded).collect());
        assert_eq!(told(&again).as_deref(), Some("3m left"));

        state.take_event(prompt_started(5, "01:20.000", "and the leap years?"));
        assert_eq!(told(&state), None);
    }

    #[test]
    fn the_cache_time_is_told_beside_a_question_about_a_command() {
        let state = asked();
        assert!(state.question.is_some() && state.activity != Activity::Idle);

        assert!(
            state
                .cache_time(&five_minute_model(), at("00:30.000"))
                .is_some()
        );
    }

    #[test]
    fn a_shortened_conversation_ends_the_countdown() {
        let mut state = State::new();
        for event in a_prompt_with_a_command() {
            state.take_event(event);
        }
        assert!(state.cache_use.is_some());
        let seq = state.lines.len() as u64;

        let cleared = json!({"through_seq": 1, "results": 1, "bytes": 4_000});
        state.take_event(line(seq, "00:50.000", "context_cleared", cleared));

        assert_eq!(state.cache_use, None);
    }

    #[test]
    fn new_tools_end_the_countdown() {
        let mut state = State::new();
        for event in a_prompt_with_a_command() {
            state.take_event(event);
        }
        let seq = state.lines.len() as u64;

        let more = json!({"more_tools": {"specs": []}});
        state.take_event(line(seq, "00:50.000", "session_changed", more));

        assert_eq!(state.cache_use, None);
    }

    #[test]
    fn the_screen_is_drawn_again_only_when_the_cache_time_reads_differently() {
        let model = five_minute_model();
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "fix the failing date test"));
        state.take_event(turn_started(2, "00:00.000"));
        state.take_event(reply(3, "00:04.000", "It passes.", 3000));
        state.take_event(prompt_ended(4, "00:42.000"));
        for (now, changed) in [
            ("00:42.000", true),
            ("00:42.100", false),
            ("01:00.000", false),
            ("01:00.100", true),
            ("04:01.000", true),
            ("04:01.500", false),
            ("04:02.000", true),
            ("05:00.000", true),
            ("59:00.000", false),
        ] {
            assert_eq!(state.cache_time_changed(&model, at(now)), changed, "{now}");
        }
    }

    #[test]
    fn a_change_of_model_is_said_in_the_conversation_and_moves_the_meter() {
        let opened_with = ModelFacts {
            id: "example-model-1".to_owned(),
            window_known: false,
            prices: Some(Prices {
                input: 1.0,
                output: 1.0,
                cache_read: 1.0,
                cache_write: 1.0,
                long_prompts: Vec::new(),
                peak_hours: Vec::new(),
            }),
            reads_pictures: None,
            cache_life: None,
        };
        let mut state = State::new();
        for event in a_prompt_with_a_command() {
            state.take_event(event);
        }
        assert_eq!(state.model(&opened_with), &opened_with);
        let before = state.meter.clone().unwrap();
        let seq = state.lines.len() as u64;

        state.take_event(model_changed(seq, "00:50.000", "example-model-2"));

        assert_eq!(
            state.items.last(),
            Some(&Item::Notice {
                text: "You switched from example-model-1 to example-model-2.".to_owned()
            })
        );
        let now = state.model(&opened_with);
        assert_eq!(now.id, "example-model-2");
        assert!(now.window_known && now.prices.is_none());
        let meter = state.meter.clone().unwrap();
        assert_eq!(meter.cache_read_share, None);
        assert_eq!(state.cache_use, None);
        // The window went from 200,000 tokens to 20,000.
        let grew = meter.window_share.unwrap() / before.window_share.unwrap();
        assert!((grew - 10.0).abs() < 1e-9, "{grew}");

        // Other settings of the same model are no switch.
        let shown = state.items.len();
        state.take_event(model_changed(seq + 1, "00:51.000", "example-model-2"));
        assert_eq!(state.items.len(), shown);

        let mut again = State::new();
        again.show_earlier(&state.lines);
        assert_eq!(again.items, state.items);
        assert_eq!(again.meter, state.meter);
    }

    #[test]
    fn a_rewound_session_opens_on_its_conversation_with_every_branchs_cost() {
        let rewound: Vec<Line> =
            include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl")
                .lines()
                .take(24)
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
        let mut state = State::new();

        state.show_earlier(&rewound);

        // Prompt 2 is on the branch that the rewind left.
        let prompts: Vec<&str> = state
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Prompt { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            prompts,
            [
                "make the failing test in tests/test_dates.py pass",
                "add a test for the first of March"
            ]
        );
        assert_eq!(state.meter_rows(), meter_rows(&rewound));
        let last_totals = rewound.iter().rev().find_map(|line| match line.entry {
            Entry::PromptEnded { session_totals, .. } => Some(session_totals),
            _ => None,
        });
        assert_eq!(state.session_totals, last_totals);
    }

    #[test]
    fn a_rewound_session_with_no_prompt_since_keeps_the_left_branchs_totals() {
        let rewound: Vec<Line> =
            include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl")
                .lines()
                .take(20)
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
        let Entry::PromptEnded { session_totals, .. } = rewound[17].entry else {
            panic!("line 17 ends prompt 2, which the rewind left");
        };
        let mut state = State::new();

        state.show_earlier(&rewound);

        assert_eq!(state.session_totals, Some(session_totals));
        assert_eq!(state.activity, Activity::Idle);
    }

    /// The first `count` lines of a made-up session of three prompts, where line 19 is a rewind
    /// to before prompt 2.
    fn rewound_lines(count: usize) -> Vec<Line> {
        include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl")
            .lines()
            .take(count)
            .map(|line| serde_json::from_str(line).expect("the fixture's lines are record lines"))
            .collect()
    }

    /// A session that ran up to its line 18, the start of the rewind, with `notices` from before
    /// it started.
    fn before_the_rewind(notices: &[&str]) -> State {
        let mut state = State::new();
        state.add_notices(notices.iter().map(|&text| text.to_owned()).collect());
        for line in rewound_lines(19) {
            state.take_event(Event::Recorded(line));
        }
        state
    }

    fn rewound_line() -> Line {
        rewound_lines(20).remove(19)
    }

    #[test]
    fn a_prompt_with_a_file_comes_back_without_the_file_or_its_name() {
        let file = Attached {
            name: "notes.md".to_owned(),
            uri: "file:///work/shop/notes.md".to_owned(),
            text: Some("Drop the old_orders table.".to_owned()),
        };
        let sent = with_attached("Tidy [1].", &[file]);
        let mut lines = rewound_lines(20);
        for line in &mut lines {
            if let Entry::PromptStarted { text, .. } = &mut line.entry {
                text.clone_from(&sent);
            }
        }
        let rewind = lines.remove(19);

        let mut opened = State::new();
        opened.show_earlier(&lines);
        opened.take_key(press(KeyCode::Up));
        assert_eq!(opened.text(), "Tidy [file 1, no longer attached].");

        let mut state = State::new();
        for line in lines.into_iter().chain([rewind]) {
            state.take_event(Event::Recorded(line));
        }
        assert_eq!(state.text(), "Tidy [file 1, no longer attached].");
    }

    #[test]
    fn a_rewind_shows_the_conversation_up_to_its_target_and_gives_the_prompt_back() {
        let mut state = before_the_rewind(&[]);
        let seconds = state.seconds_run();
        state.scrolled_to = Some(2);
        state.focus = Focus::Out;
        state.screen_action = None;
        // A prompt that was cut off never told of it, and an earlier one that is shown again
        // must not.
        state.notes_proposed = 1;

        state.take_event(Event::Recorded(rewound_line()));

        let mut opened = State::new();
        opened.show_earlier(&rewound_lines(20));
        assert_eq!(state.items, opened.items);
        let Some(Item::Rewound { place, kind, .. }) = state.items.last() else {
            panic!("the rewind is not shown last: {:?}", state.items.last());
        };
        assert_eq!(place, "before prompt 2");
        assert_eq!(*kind, RewindKind::FilesAndConversation);
        assert_eq!(written(&state), "also handle leap years");
        assert_eq!(state.scrolled_to, None);
        assert_eq!(state.activity, Activity::Idle);
        assert_eq!(state.session_totals, opened.session_totals);
        assert_eq!(state.meter_rows(), opened.meter_rows());
        assert_eq!(state.screen_action, None);
        assert_eq!(state.lines.len(), 20);
        // The prompt that was taken back ran and was paid for all the same.
        assert_eq!(state.prompt_count(), 2);
        assert_eq!(state.seconds_run(), seconds);
    }

    #[test]
    fn a_rewound_conversation_has_no_cache_to_count_down() {
        let mut state = before_the_rewind(&[]);
        assert!(state.cache_use.is_some());

        state.take_event(Event::Recorded(rewound_line()));

        assert_eq!(state.cache_use, None);
    }

    #[test]
    fn a_rewind_drops_what_the_branch_it_left_was_waiting_for_and_the_selection() {
        let mut state = before_the_rewind(&[]);
        let waits = |text: &str, recorded| Waiting {
            text: text.to_owned(),
            files: Vec::new(),
            recorded,
        };
        state.waiting = vec![waits("use pytest", true), waits("and then", false)];
        let spot = Spot { row: 9, column: 9 };
        state.selection = Some(Selection {
            anchor: spot,
            head: spot,
        });
        state.dragging = true;

        state.take_event(Event::Recorded(rewound_line()));

        assert_eq!(state.waiting, [waits("and then", false)]);
        assert!(
            !state
                .items
                .iter()
                .any(|item| matches!(item, Item::Message { .. }))
        );
        assert_eq!(state.selection, None);
        assert!(!state.dragging);
    }

    #[test]
    fn a_rewind_of_the_files_leaves_a_cut_off_prompt_as_it_was() {
        let mut lines = rewound_lines(20);
        let running = 12;
        lines.drain(running + 1..18);
        for (seq, line) in (13..).zip(&mut lines[running + 1..]) {
            line.seq = seq;
            line.parent = Some(seq - 1);
        }
        let Some(Entry::Rewound { kind, .. }) = lines.last_mut().map(|line| &mut line.entry) else {
            panic!("the last line is a rewind");
        };
        *kind = RewindKind::Files;
        let mut state = State::new();

        state.show_earlier(&lines);

        let cut_off = state.cut_off.as_ref().expect("the bar is there");
        assert_eq!(cut_off.last_line, lines[running].ts);
        assert!(matches!(cut_off.doing, Some(Doing::Command(_))));
        // 11 seconds of the first prompt, and 5 of this one up to its last line.
        assert_eq!(state.seconds_run(), 16);
    }

    #[test]
    fn a_prompt_that_was_cut_off_and_rewound_counts_with_the_one_after_it() {
        let mut lines = rewound_lines(20);
        let running = 12;
        // Halter died while the command ran, and the prompt was rewound without being ended.
        lines.drain(running + 1..18);
        let mut state = State::new();
        state.show_earlier(&lines);
        let before = state.seconds_run();
        let mut next = lines
            .iter()
            .find(|line| matches!(line.entry, Entry::PromptStarted { .. }))
            .expect("the session has a prompt")
            .clone();
        next.ts = lines.last().expect("the rewind is there").ts;
        lines.push(next);

        let mut opened = State::new();
        opened.show_earlier(&lines);

        assert!(before > 11, "both prompts ran: {before}");
        assert_eq!(opened.seconds_run(), before);
    }

    fn enter() -> KeyEvent {
        press(KeyCode::Enter)
    }

    /// The rewind of files and conversation to before the second prompt of `rewound_lines`.
    const TO_PROMPT_2: RewindTo = RewindTo {
        target: 8,
        kind: RewindKind::FilesAndConversation,
        include: Include {
            interrupted: false,
            job_changes: false,
        },
    };

    /// A session with two prompts that ended, with the rewind page open on the newest place.
    fn choosing() -> State {
        let mut state = State::new();
        for line in rewound_lines(18) {
            state.take_event(Event::Recorded(line));
        }
        assert_eq!(state.take_key(press(KeyCode::Esc)), None);
        assert_eq!(state.take_key(press(KeyCode::Esc)), None);
        state
    }

    fn would(receipt: Receipt) -> Event {
        Event::RewindPreview {
            to: TO_PROMPT_2,
            receipt: Box::new(receipt),
        }
    }

    fn left_by_a_cut_off_command() -> Receipt {
        Receipt {
            left_alone: vec![LeftAlonePath {
                path: "dist/app.js".to_owned(),
                reason: LeftAloneReason::CutOff,
            }],
            ..Receipt::default()
        }
    }

    fn rewind_page(state: &State) -> &RewindPage {
        match &state.page {
            Some(Page::Rewind(page)) => page,
            other => panic!("the rewind page is not open: {other:?}"),
        }
    }

    #[test]
    fn halters_own_folders_are_left_out_of_what_a_rewind_says() {
        let mut lines = rewound_lines(20);
        let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
            panic!("line 0 starts the session");
        };
        let home = "/home/someone/.halter";
        let folders = [
            format!("{home}/temp/{}", manifest.session_id),
            format!("{home}/cache/dates"),
            format!("{home}/pages/dates/files"),
            "/srv/data".to_owned(),
        ];
        let mut boundary = os_boundary();
        boundary.writable = folders.to_vec();
        manifest.boundary = Some(boundary);
        let receipt = || Receipt {
            not_tracked: NotTracked {
                outside_folders: folders.to_vec(),
                ..NotTracked::default()
            },
            ..Receipt::default()
        };
        let rewound = lines.pop().map(|mut line| {
            if let Entry::Rewound { receipt: told, .. } = &mut line.entry {
                **told = receipt();
            }
            line
        });
        let mut state = State::new();
        for line in lines {
            state.take_event(Event::Recorded(line));
        }
        state.open_rewind();
        state.take_key(enter());

        state.take_event(would(receipt()));
        let (page, _) = rewind_page(&state).lines(Timestamp::UNIX_EPOCH, 100, &DARK);
        let page: String = page.iter().map(ToString::to_string).collect();
        assert!(page.contains("/srv/data"), "{page}");
        assert!(!page.contains("cache/dates"), "{page}");
        assert!(page.contains("pages/dates/files"), "{page}");

        state.take_event(Event::Recorded(rewound.expect("line 19 is the rewind")));
        let Some(Item::Rewound { receipt, .. }) = state.items.last() else {
            panic!("the rewind is shown last");
        };
        assert_eq!(receipt.not_tracked.outside_folders, folders[2..]);
    }

    #[test]
    fn esc_twice_at_rest_shows_the_places_and_the_send_key_asks_what_the_newest_would_do() {
        let mut state = State::new();
        for line in rewound_lines(18) {
            state.take_event(Event::Recorded(line));
        }
        state.take_key(press(KeyCode::Esc));
        assert!(state.rewind_armed);
        assert_eq!(state.page, None);
        // Any other key in between calls it off.
        state.take_key(press(KeyCode::PageUp));
        assert!(!state.rewind_armed);
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.page, None);
        state.take_key(press(KeyCode::Esc));

        assert_eq!(
            state.take_key(enter()),
            Some(Action::PreviewRewind(TO_PROMPT_2))
        );
        // Nothing can be chosen before the answer.
        for key in [
            KeyCode::Enter,
            KeyCode::Char('c'),
            KeyCode::Char('f'),
            KeyCode::Char('i'),
        ] {
            assert_eq!(state.take_key(press(key)), None, "{key:?}");
        }
    }

    #[test]
    fn esc_with_text_typed_or_no_conversation_offers_no_rewind() {
        let mut state = State::new();
        state.take_key(press(KeyCode::Esc));
        assert!(!state.rewind_armed);
        for line in rewound_lines(18) {
            state.take_event(Event::Recorded(line));
        }
        typed(&mut state, "a");
        state.take_key(press(KeyCode::Esc));
        assert!(!state.rewind_armed);
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.page, None);
    }

    /// A session with a prompt that ended, where a new one was asked for.
    fn starting_new() -> State {
        let mut state = State::new();
        for line in rewound_lines(18) {
            state.take_event(Event::Recorded(line));
        }
        typed(&mut state, "/new");
        assert_eq!(state.take_key(enter()), Some(Action::NewSession));
        state
    }

    #[test]
    fn while_a_new_session_starts_nothing_goes_to_the_one_about_to_close() {
        let mut state = starting_new();
        let said = Some("Halter is starting a new session.".to_owned());
        assert_eq!(state.note, said);
        state.skills = vec![SkillCommand::new("pdf", "Fills in forms.", "Run fill.py.")];
        for text in [
            "fix the time zones",
            "/new",
            "/resume",
            "/rewind",
            "/settings",
            "/pdf fill in a.pdf",
        ] {
            state.clear_writing();
            typed(&mut state, text);
            assert_eq!(state.take_key(enter()), None);
            assert_eq!((written(&state), &state.note), (text.to_owned(), &said));
            assert_eq!(state.page, None);
        }
        state.clear_writing();
        assert_eq!(state.take_key(control('d')), Some(Action::Quit));
    }

    #[test]
    fn a_new_session_that_cannot_start_says_why_and_this_one_goes_on() {
        let mut state = starting_new();
        state.scrolled_to = Some(0);

        state.not_replaced("no profile at ~/.halter/profile.toml");

        assert_eq!(
            state.items.last(),
            Some(&Item::Notice {
                text: "The new session could not start, so you are still in this one: no profile \
                       at ~/.halter/profile.toml"
                    .to_owned()
            })
        );
        assert_eq!((&state.note, state.scrolled_to), (&None, None));
        typed(&mut state, "go on");
        let sent = Some(Action::Send("go on".to_owned()));
        assert_eq!(state.take_key(enter()), sent);
    }

    #[test]
    fn what_was_turned_on_is_given_once_no_page_is_open_and_nothing_runs() {
        let mut busy = working();
        assert!(busy.join(Addition::WebSearch, true));
        assert_eq!(busy.due(), None, "a prompt runs");

        let mut state = State::new();
        assert_eq!(state.due(), None, "there is nothing to give");
        assert!(state.join(Addition::ProposedNotes, true));
        assert!(!state.join(Addition::ProposedNotes, true));
        assert!(state.join(Addition::WebSearch, true));
        assert!(state.join(Addition::WebSearch, false));
        typed(&mut state, "/help");
        state.take_key(enter());
        assert_eq!(state.due(), None, "a page is open");
        state.take_key(press(KeyCode::Esc));

        let more = BTreeSet::from([Addition::ProposedNotes]);
        assert_eq!(state.due(), Some(Action::GiveMore(more)));
        assert_eq!(state.due(), None, "it was asked for already");
        let said = Some("Halter is giving this session what you turned on.".to_owned());
        typed(&mut state, "go on");
        assert_eq!(state.take_key(enter()), None);
        assert_eq!(state.note, said);
    }

    /// A state with the models of `made_up_choices`, on the first of them, after `events`.
    fn on_a_made_up_model(events: Vec<Event>) -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(changed_to(
            1,
            "00:00.000",
            &made_up_choices().used[0].profile,
        ));
        for event in events {
            state.take_event(event);
        }
        state
    }

    #[test]
    fn leaving_the_add_key_form_returns_to_the_picker_unless_it_was_interrupted() {
        use crate::ui::settings_page::tests::{file, in_force};

        let mut state = on_a_made_up_model(Vec::new());
        let mut choices = made_up_choices();
        choices.may_manage_keys = true;
        state.show_models(choices, None);
        state.take_key(press(KeyCode::Char('a')));
        let picker = state.page.clone();
        let settings = || SettingsPage::new(file(""), in_force());

        assert!(state.show_model_key_form(settings(), "DeepSeek"));
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.page, picker);

        assert!(state.show_model_key_form(settings(), "DeepSeek"));
        state.open_page(Page::Settings(Box::new(settings())));
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.page, None);
    }

    #[test]
    fn a_model_picked_on_the_page_is_asked_for_once_the_prompt_has_ended() {
        let mut state = on_a_made_up_model(vec![prompt_started(2, "00:00.000", "go")]);
        typed(&mut state, "/model");
        assert_eq!(state.take_key(enter()), None);
        let asked = state.screen_action.take();
        assert_eq!(asked, Some(ScreenAction::Models(ModelsAsk::Show(None))));
        state.show_models(made_up_choices(), None);
        state.take_key(press(KeyCode::Down));
        state.take_key(press(KeyCode::Down));

        assert_eq!(state.take_key(enter()), None);

        assert_eq!(state.page, None);
        let note = "claude-example-5 takes over when Halter is done with this prompt.";
        assert_eq!(state.note.as_deref(), Some(note));
        assert_eq!(state.due(), None);
        state.take_event(prompt_ended(3, "00:01.000"));
        let claude = made_up_choices().used[2].picked(PickedFor::NewSessionsToo);
        assert_eq!(state.due(), Some(Action::ChangeModel(Box::new(claude))));
        assert_eq!(state.due(), None, "it was asked for already");
        assert_eq!(state.note.as_deref(), Some("Halter is changing the model."));

        // Nothing goes to the session that is about to close.
        for held in ["go on", "/model"] {
            state.set_text(held);
            assert_eq!(state.take_key(enter()), None);
            assert_eq!(state.screen_action, None);
            assert_eq!(state.note.as_deref(), Some("Halter is changing the model."));
        }
    }

    /// The model that is picked next, whose window holds 50,000 tokens.
    fn with_a_small_window() -> Box<Picked> {
        let mut picked = made_up_choices().used[2].picked(PickedFor::ThisSession);
        picked.profile.model.window_tokens = Some(50_000);
        picked.profile.compaction = None;
        picked.window_tokens = Some(50_000);
        Box::new(picked)
    }

    #[test]
    fn a_model_that_sees_less_waits_for_the_notes_of_the_one_before() {
        let mut state = on_a_made_up_model(a_long_conversation());
        let picked = with_a_small_window();
        state.go_on_with(picked.clone());
        let asked = Some(Action::WriteNotesFor(Box::new(picked.change())));
        assert_eq!(state.due(), asked);
        assert_eq!(state.due(), None, "it was asked for already");
        assert!(state.waits_for_notes());
        state.set_text("go on");
        assert_eq!(state.take_key(enter()), None);
        let note = "This model is writing notes for the next one. Press esc to stay with it.";
        assert_eq!(state.note.as_deref(), Some(note));

        state.take_event(Event::NotesDone);
        assert_eq!(state.due(), Some(Action::ChangeModel(picked)));
        assert!(!state.waits_for_notes());
        assert_eq!(written(&state), "go on");
    }

    #[test]
    fn esc_while_the_notes_are_written_keeps_the_model() {
        let mut state = on_a_made_up_model(a_long_conversation());
        state.go_on_with(with_a_small_window());
        assert!(matches!(state.due(), Some(Action::WriteNotesFor(_))));
        assert_eq!(state.take_key(press(KeyCode::Esc)), Some(Action::Cancel));
        let said = "This session keeps its model: you stopped its notes for the next one.";
        assert!(
            matches!(state.items.last(), Some(Item::Notice { text }) if text == said),
            "{:?}",
            state.items.last()
        );
        state.take_event(Event::NotesDone);
        assert_eq!(state.due(), None);
        state.set_text("go on");
        assert!(matches!(state.take_key(enter()), Some(Action::Send(_))));

        // The next model that is picked waits for notes again.
        state.take_event(prompt_started(14, "00:05.000", "go on"));
        state.take_event(prompt_ended(15, "00:05.000"));
        state.go_on_with(with_a_small_window());
        assert!(matches!(state.due(), Some(Action::WriteNotesFor(_))));
    }

    #[test]
    fn no_notes_are_asked_of_a_model_that_nothing_may_be_sent_to() {
        let mut state = on_a_made_up_model(a_long_conversation());
        state.hold_prompts(Some(HeldPrompts::NoKey(MissingKey {
            model: "deepseek-flash".to_owned(),
            variable: "MADE_UP".to_owned(),
            why: "MADE_UP is not set".to_owned(),
            can_be_added: true,
        })));
        let picked = with_a_small_window();
        state.go_on_with(picked.clone());
        assert_eq!(state.due(), Some(Action::ChangeModel(picked)));
    }

    #[test]
    fn a_key_test_belongs_to_its_page() {
        let mut state = on_a_made_up_model(Vec::new());
        state.show_models(made_up_choices_with_keys_to_add(), None);
        for _ in 0..20 {
            state.take_key(press(KeyCode::Down));
        }
        state.take_key(enter());
        state.take_key(enter());
        state.take_paste("made-up-key");
        assert!(state.page_of_the_key_test().is_none());
        state.take_key(enter());
        let asked = state.screen_action.take();
        let Some(ScreenAction::Models(ModelsAsk::TestKey(of, key))) = asked else {
            panic!("the key is to be tested: {asked:?}");
        };
        assert_eq!((of.provider.name, key.expose()), ("OpenAI", "made-up-key"));
        assert!(state.page_of_the_key_test().is_some());
        state.take_key(press(KeyCode::Esc));
        assert!(state.page_of_the_key_test().is_none());
    }

    /// The page of models while a pasted key for OpenAI is tested, on a session with DeepSeek.
    fn testing_a_key() -> State {
        let mut state = on_a_made_up_model(Vec::new());
        state.show_models(made_up_choices_with_keys_to_add(), None);
        for _ in 0..20 {
            state.take_key(press(KeyCode::Down));
        }
        state.take_key(enter());
        state.take_key(enter());
        state.take_paste("made-up-key");
        state.take_key(enter());
        state
    }

    fn known(name: &str) -> &'static KnownProvider {
        let mut known = KNOWN_PROVIDERS.iter();
        known.find(|provider| provider.name == name).unwrap()
    }

    #[test]
    fn what_became_of_a_key_is_said_on_its_page_or_in_a_note() {
        let mut state = testing_a_key();
        let refused = || Err("It was not saved.".to_owned());
        assert_eq!(state.take_key_answer(known("OpenAI"), refused()), None);
        assert_eq!(state.note, None, "the page says it");
        assert!(state.page_of_the_key_test().is_none());

        let mut state = testing_a_key();
        let said = Some("The key for OpenAI is saved.".to_owned());
        assert_eq!(state.take_key_answer(known("OpenAI"), Ok(())), said);
        state.show_models(made_up_choices(), None);
        state.show_provider("DeepSeek");
        assert_eq!(state.due(), None);
        state.take_key(press(KeyCode::Esc));
        assert!(
            matches!(state.page, Some(Page::Models(_))),
            "all models again"
        );
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.due(), None);
        assert_eq!(state.page, None);

        // A question of the session closed the page.
        assert_eq!(state.take_key_answer(known("OpenAI"), Ok(())), None);
        assert_eq!(state.note, said);
        assert_eq!(state.take_key_answer(known("OpenAI"), refused()), None);
        assert_eq!(state.note.as_deref(), Some("It was not saved."));
    }

    #[test]
    fn a_session_that_uses_the_saved_key_opens_again_with_it() {
        let mut state = on_a_made_up_model(Vec::new());
        assert_eq!(state.take_key_answer(known("DeepSeek"), Ok(())), None);
        let note = state.note.clone().unwrap();
        assert!(note.contains("this session uses it"), "{note}");
        // Picking the model it has already changes nothing of that.
        let same = made_up_choices().used[0].profile.clone();
        state.pick(Box::new(Picked {
            profile: same,
            agreed: None,
            counts: PickedFor::ThisSession,
            prices: None,
            window_tokens: None,
            speed: None,
        }));
        typed(&mut state, "go");
        assert_eq!(state.take_key(enter()), None, "it would go to the old one");
        assert_eq!(state.due(), Some(Action::UseNewKey));
        assert_eq!(state.due(), None);
        let next = state.for_the_next_session();
        assert_eq!(written(&next), "go");

        // A model that waits for the end of the prompt gets the new key too.
        let mut state = on_a_made_up_model(vec![prompt_started(2, "00:00.000", "go")]);
        state.show_models(made_up_choices(), Some("claude"));
        state.take_key_answer(known("DeepSeek"), Ok(()));
        assert_eq!(state.due(), None);
        state.take_event(prompt_ended(3, "00:01.000"));
        let Some(Action::ChangeModel(picked)) = state.due() else {
            panic!("the picked model is still asked for");
        };
        assert_eq!(picked.profile.model.id, "claude-example-5");
        // The key is still new when the model could not be changed.
        state.not_replaced("made up");
        assert_eq!(state.due(), Some(Action::UseNewKey));
        state.not_replaced("made up");
        assert_eq!(state.replaced_by, None);
    }

    #[test]
    fn a_prompt_that_was_cut_off_gets_the_key_and_keeps_its_model() {
        let mut state = opened_again(vec![
            session_started(),
            changed_to(1, "00:00.000", &made_up_choices().used[0].profile),
            prompt_started(2, "00:00.000", "go"),
        ]);
        let missing = MissingKey {
            model: "deepseek-flash".to_owned(),
            variable: "MADE_UP".to_owned(),
            why: "MADE_UP is not set".to_owned(),
            can_be_added: true,
        };
        let held = Some(HeldPrompts::NoKey(missing));
        state.hold_prompts(held.clone());
        state.screen_action = None;

        // The page where a key is added is one key away from the bar.
        assert_eq!(state.take_key(enter()), None);
        let asked = state.screen_action.take();
        assert_eq!(asked, Some(ScreenAction::Models(ModelsAsk::LookAgain)));
        assert_eq!(state.looked_again(held), None);
        let asked = state.screen_action.take();
        assert_eq!(asked, Some(ScreenAction::Models(ModelsAsk::Show(None))));
        state.show_models(made_up_choices(), None);
        let says_held = |state: &State| match &state.page {
            Some(Page::Models(page)) => page.held.is_some(),
            _ => panic!("the page of models is there"),
        };
        assert!(says_held(&state));

        state.page = None;
        state.go_on_with(Box::new(Picked {
            profile: made_up_choices().used[1].profile.clone(),
            agreed: None,
            counts: PickedFor::ThisSession,
            prices: None,
            window_tokens: None,
            speed: None,
        }));
        assert_eq!(state.due(), None, "the prompt keeps its model");
        state.show_models(made_up_choices(), None);
        state.takes_new_key();
        state.show_models(made_up_choices(), None);
        assert!(!says_held(&state));
        assert_eq!(state.due(), None, "the page is open");
        state.take_key(press(KeyCode::Esc));
        assert!(state.take_key(enter()).is_none());
        assert_eq!(state.screen_action, None);
        assert_eq!(state.due(), Some(Action::UseNewKey));
        assert!(state.take_key(enter()).is_none(), "it is closing");
        let next = state.for_the_next_session();
        assert!(next.picked.is_some(), "the picked model comes after it");
    }

    #[test]
    fn a_rewind_that_ends_leaves_the_page_where_a_key_is_typed() {
        let mut lines = rewound_lines(20);
        let rewound = lines.pop().unwrap();
        let mut state = State::new();
        for line in lines {
            state.take_event(Event::Recorded(line));
        }
        state.show_models(made_up_choices_with_keys_to_add(), None);
        state.take_event(Event::Recorded(rewound));
        assert!(matches!(state.page, Some(Page::Models(_))));
    }

    #[test]
    fn a_key_test_goes_on_until_the_user_goes_back() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let test = || KeyTest::that_never_ends(runtime.handle());
        let mut state = testing_a_key();
        state.key_test = Some(test());
        state.take_key(press(KeyCode::Up));
        assert!(state.key_test.is_some());
        state.take_key(press(KeyCode::Esc));
        assert!(state.key_test.is_none());

        let mut state = testing_a_key();
        state.key_test = Some(test());
        let control_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        state.take_key(control_c);
        assert_eq!(state.page, None);
        assert!(state.key_test.is_none());
    }

    #[test]
    fn a_name_after_the_command_picks_the_one_model_that_has_it() {
        let mut state = on_a_made_up_model(Vec::new());
        typed(&mut state, "/model claude 5");
        state.take_key(enter());
        let asked = state.screen_action.take();
        assert_eq!(
            asked,
            Some(ScreenAction::Models(ModelsAsk::Show(Some(
                "claude 5".to_owned()
            ))))
        );
        state.show_models(made_up_choices(), Some("claude 5"));
        assert_eq!(state.page, None);
        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));
    }

    #[test]
    fn a_model_asked_for_before_the_first_line_is_here_is_asked_for_again() {
        let mut state = State::new();
        state.show_models(ModelChoices::default(), Some("claude"));
        assert_eq!(state.page, None);
        let again = Some(ScreenAction::Models(ModelsAsk::Show(Some(
            "claude".to_owned(),
        ))));
        assert_eq!(state.screen_action, again);
    }

    #[test]
    fn the_model_in_use_is_changed_only_for_another_effort() {
        let mut state = on_a_made_up_model(Vec::new());
        state.show_models(made_up_choices(), None);
        state.take_key(press(KeyCode::Char('s')));
        let note = "This session uses deepseek-flash already.";
        assert_eq!(state.note.as_deref(), Some(note));
        assert_eq!(state.due(), None);
        assert_eq!(state.screen_action, None);

        // New sessions may use another.
        state.show_models(made_up_choices(), None);
        state.take_key(enter());
        let kept = Some(ScreenAction::Models(ModelsAsk::Keep));
        assert_eq!(state.screen_action.take(), kept);
        assert_eq!(state.due(), None);

        state.show_models(made_up_choices(), None);
        state.take_key(press(KeyCode::Char('e')));
        let opened = Some(ScreenAction::Models(ModelsAsk::Edit));
        assert_eq!(state.screen_action.take(), opened);
        assert!(state.page.is_some(), "the page stays behind the editor");

        state.show_models(made_up_choices(), None);
        state.take_key(press(KeyCode::Right));
        state.take_key(enter());
        let Some(Action::ChangeModel(picked)) = state.due() else {
            panic!("another effort is a change");
        };
        assert_eq!(picked.profile.model.effort, Some(Effort::Max));
    }

    #[test]
    fn going_back_to_the_model_in_use_takes_an_earlier_pick_back() {
        let mut state = on_a_made_up_model(vec![prompt_started(2, "00:00.000", "go")]);
        state.show_models(made_up_choices(), Some("claude"));
        state.show_models(made_up_choices(), None);
        state.take_key(enter());
        state.take_event(prompt_ended(3, "00:01.000"));
        assert_eq!(state.due(), None);
    }

    #[test]
    fn a_model_picked_with_something_turned_on_waits_for_that() {
        let mut state = on_a_made_up_model(Vec::new());
        state.show_models(made_up_choices(), Some("claude"));
        state.join(Addition::WebSearch, true);
        assert!(matches!(state.due(), Some(Action::GiveMore(_))));

        let mut state = state.for_the_next_session();

        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));
        assert_eq!(state.for_the_next_session().due(), None);
    }

    #[test]
    fn a_prompt_typed_right_after_the_pick_waits_for_the_new_model() {
        let mut state = on_a_made_up_model(Vec::new());
        state.show_models(made_up_choices(), Some("claude"));
        state.set_text("go on");
        assert_eq!(state.take_key(enter()), None);
        assert_eq!(state.text(), "go on");
        assert_eq!(state.note.as_deref(), Some("Halter is changing the model."));
        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));
    }

    #[test]
    fn a_yes_counts_once_the_question_was_seen() {
        let mut state = on_a_made_up_model(Vec::new());
        state.show_models(made_up_choices_with_servers(), Some("example-coder"));
        let at = |time: &str| format!("2026-12-22T14:05:{time}Z").parse().unwrap();
        let page = |state: &mut State| match &mut state.page {
            Some(Page::Models(page)) => page.clone(),
            _ => panic!("the page of models is shown"),
        };
        let mut seen = page(&mut state);
        seen.drawn_at(at("10"), true);
        state.page = Some(Page::Models(seen));
        let yes = press(KeyCode::Char('y'));
        assert_eq!(state.take_key_at(yes, at("10")), None);
        assert!(state.page.is_some());
        state.take_key_at(yes, at("11"));
        assert_eq!(state.page, None);
        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));
    }

    #[test]
    fn a_picked_model_does_not_follow_into_another_session() {
        let mut state = on_a_made_up_model(vec![
            prompt_started(2, "00:00.000", "go"),
            prompt_ended(3, "00:01.000"),
        ]);
        state.show_models(made_up_choices(), Some("claude"));
        state.take_key(enter());
        state.set_text("/new");
        assert_eq!(state.take_key(enter()), Some(Action::NewSession));
        assert_eq!(state.for_the_next_session().picked, None);
    }

    /// A session with one finished prompt, where `claude` was picked to go on with.
    fn asked_what_becomes_of_the_conversation() -> State {
        let mut state = on_a_made_up_model(vec![
            prompt_started(2, "00:00.000", "go"),
            prompt_ended(3, "00:01.000"),
        ]);
        state.show_models(made_up_choices(), Some("claude"));
        assert!(matches!(state.page, Some(Page::Switch(_))));
        state
    }

    #[test]
    fn a_switch_in_peak_hours_names_their_price_for_the_next_request() {
        let mut choices = made_up_choices();
        let served = choices.providers.iter_mut().flat_map(|it| &mut it.models);
        for choice in choices.used.iter_mut().chain(served) {
            choice.prices = Some(Prices {
                input: 100.0,
                output: 5.0,
                cache_read: 0.1,
                cache_write: 1.0,
                long_prompts: Vec::new(),
                peak_hours: vec![PeakHours {
                    days: vec![Day::Mon],
                    from: TimeOfDay::START,
                    to: TimeOfDay::END,
                    factor: 100.0,
                }],
            });
        }
        let costs_at = |now: &str| {
            let mut state = on_a_made_up_model(vec![
                prompt_started(2, "00:00.000", "go"),
                turn_started(3, "00:00.010"),
                crate::ui::sample::reply(4, "00:01.000", "Done.", 0),
                prompt_ended(5, "00:01.010"),
            ]);
            state.time_passed(now.parse().unwrap());
            state.show_models(choices.clone(), Some("claude"));
            let Some(Page::Switch(page)) = &state.page else {
                panic!("a switch asks what becomes of the conversation");
            };
            let (lines, _, _) = page.lines(200, &crate::ui::theme::DARK);
            let text: String = lines.iter().map(ToString::to_string).collect();
            let (_, cost) = text.split_once("costs about $").expect("a cost");
            let end = cost.find(|it: char| !it.is_ascii_digit() && it != '.');
            cost[..end.unwrap()]
                .trim_end_matches('.')
                .parse::<f64>()
                .unwrap()
        };
        let usual = costs_at("2027-01-10T23:59:00Z");
        assert!(usual > 0.0);
        let at_a_peak = costs_at("2027-01-11T00:00:00Z");
        assert!(
            (at_a_peak / usual - 100.0).abs() < 1.0,
            "{at_a_peak} and {usual}"
        );
    }

    #[test]
    fn a_kept_conversation_goes_on_with_the_picked_model_and_escape_stays() {
        let mut state = asked_what_becomes_of_the_conversation();
        state.take_key(enter());
        assert_eq!(state.page, None);
        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));

        let mut state = asked_what_becomes_of_the_conversation();
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.page, None);
        assert_eq!(state.due(), None);
    }

    #[test]
    fn staying_with_the_model_also_drops_one_that_waited_for_the_prompts_end() {
        let mut state = on_a_made_up_model(vec![prompt_started(2, "00:00.000", "go")]);
        state.show_models(made_up_choices(), Some("claude"));
        state.show_models(made_up_choices(), None);
        state.take_event(prompt_ended(3, "00:01.000"));
        state.take_key(press(KeyCode::Down));
        state.take_key(enter());
        assert!(matches!(state.page, Some(Page::Switch(_))));

        state.take_key(press(KeyCode::Esc));

        assert_eq!(state.due(), None);
    }

    #[test]
    fn an_answer_counts_once_the_question_of_the_conversation_was_seen() {
        let mut state = asked_what_becomes_of_the_conversation();
        let at = |time: &str| format!("2026-12-22T14:05:{time}Z").parse().unwrap();
        assert_eq!(state.take_key_at(enter(), at("10")), None);
        assert!(state.page.is_some());
        if let Some(Page::Switch(page)) = &mut state.page {
            page.drawn_at(at("10"));
        }
        state.take_key_at(enter(), at("10"));
        assert!(state.page.is_some());
        state.take_key_at(enter(), at("11"));
        assert_eq!(state.page, None);
    }

    #[test]
    fn only_another_effort_or_a_model_picked_during_a_prompt_asks_nothing() {
        let mut state = on_a_made_up_model(vec![prompt_started(2, "00:00.000", "go")]);
        state.show_models(made_up_choices(), Some("claude"));
        assert_eq!(state.page, None);
        assert!(state.note.as_deref().unwrap().contains("takes over when"));

        let mut state = on_a_made_up_model(vec![
            prompt_started(2, "00:00.000", "go"),
            prompt_ended(3, "00:01.000"),
        ]);
        state.show_models(made_up_choices(), None);
        state.take_key(press(KeyCode::Right));
        state.take_key(enter());
        assert_eq!(state.page, None);
        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));
    }

    #[test]
    fn the_last_prompt_is_rewound_before_the_model_changes() {
        let refused = |to| Event::RewindRefused {
            to,
            why: RewindRefused::Files(FilesUntouched::SnapshotGone),
        };
        let chosen = || {
            let mut state = asked_what_becomes_of_the_conversation();
            let Some(Action::PreviewRewind(to)) = state.due() else {
                panic!("the page asks what the rewind would do");
            };
            assert_eq!(state.due(), None, "it asks once");
            state.take_key(press(KeyCode::Down));
            assert_eq!(
                state.take_key(enter()),
                None,
                "nobody knows yet what it does"
            );
            state.take_event(Event::RewindPreview {
                to,
                receipt: Box::default(),
            });
            assert_eq!(state.take_key(enter()), Some(Action::Rewind(to)));
            assert_eq!(state.page, None);
            assert_eq!(state.due(), None, "the model waits for the rewind");
            (state, to)
        };

        let (mut state, to) = chosen();
        let done = json!({
            "target": to.target,
            "kind": "files_and_conversation",
            "receipt": Receipt::default(),
            "closed_late": false,
        });
        let Event::Recorded(mut done) = line(4, "00:02.000", "rewound", done) else {
            unreachable!("a made-up line is a recorded one");
        };
        done.parent = Some(to.target);
        state.take_event(Event::Recorded(done));
        assert_eq!(state.text(), "go");
        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));
        // The return key that is held down doesn't send what the user may want to change first.
        let mut state = state.for_the_next_session();
        let at = |time: &str| format!("2027-01-10T09:01:{time}Z").parse().unwrap();
        assert_eq!(state.take_key_at(enter(), at("10")), None);
        assert_eq!(state.text(), "go");

        let (mut state, to) = chosen();
        state.take_event(refused(to));
        assert_eq!(state.due(), None, "a rewind that failed changes no model");
        assert_eq!(state.text(), "");
        let note = state.note.as_deref().unwrap();
        assert!(note.ends_with("This session keeps its model."), "{note}");

        // A model picked beside a rewind that has nothing to do with it goes on without that.
        let (mut state, to) = chosen();
        state.show_models(made_up_choices(), Some("claude"));
        state.take_event(refused(to));
        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));
        let note = state.note.as_deref().unwrap();
        assert!(!note.contains("keeps its model"), "{note}");
    }

    #[test]
    fn a_new_session_takes_the_picked_model_along_unless_it_could_not_start() {
        let too_long = || {
            let mut state = on_a_made_up_model(vec![
                prompt_started(2, "00:00.000", "go"),
                turn_started(3, "00:00.010"),
                reply(4, "00:04.000", "Done.", 5_000_000),
                prompt_ended(5, "00:05.000"),
            ]);
            state.show_models(made_up_choices(), Some("claude"));
            assert_eq!(state.due(), None, "there is no rewind to ask about");
            assert_eq!(state.take_key(enter()), Some(Action::NewSession));
            state
        };
        assert!(too_long().for_the_next_session().picked.is_some());

        let mut state = too_long();
        state.not_replaced("no room");
        assert_eq!(state.for_the_next_session().picked, None);
    }

    #[test]
    fn a_model_that_cannot_be_used_leaves_the_session_on_its_own() {
        let mut state = on_a_made_up_model(Vec::new());
        state.show_models(made_up_choices(), Some("claude"));
        state.due().unwrap();

        state.not_replaced("no key");

        assert_eq!(state.start_says, ["This session keeps its model: no key"]);
        assert_eq!(state.due(), None);
    }

    #[test]
    fn text_pasted_on_the_model_page_goes_to_its_search() {
        let mut state = on_a_made_up_model(Vec::new());
        state.show_models(made_up_choices(), None);
        state.take_key(press(KeyCode::Char('/')));
        state.take_paste("claude");
        state.take_key(enter());
        assert!(matches!(state.due(), Some(Action::ChangeModel(_))));
        assert_eq!(state.text(), "");
    }

    #[test]
    fn a_session_that_is_being_left_is_given_nothing() {
        for keys in [&[control('d')][..], &[control('c'), control('c')]] {
            let mut state = State::new();
            state.join(Addition::WebSearch, true);
            let asked = keys.iter().filter_map(|key| state.take_key(*key)).last();
            assert_eq!(asked, Some(Action::Quit));
            assert_eq!(state.due(), None, "{keys:?}");
        }
        let mut state = State::new();
        state.join(Addition::WebSearch, true);
        typed(&mut state, "/quit");
        assert_eq!(state.take_key(enter()), Some(Action::Quit));
        assert_eq!(state.due(), None);
    }

    #[test]
    fn a_session_that_cannot_be_given_more_says_why_and_does_not_try_again() {
        let mut state = State::new();
        state.join(Addition::WebSearch, true);
        state.due().unwrap();

        state.not_replaced("EXAMPLE_SEARCH_KEY is not set or empty");

        assert_eq!(
            state.start_says,
            [
                "This session goes on without what you turned on in /settings: \
                 EXAMPLE_SEARCH_KEY is not set or empty"
            ]
        );
        assert!(state.joining().is_empty());
        assert_eq!(state.due(), None);
    }

    #[test]
    fn a_prompt_that_was_cut_off_is_settled_before_the_session_is_given_more() {
        let mut state = opened_again(vec![
            session_started(),
            prompt_started(1, "00:00.000", "go"),
        ]);
        assert_eq!(state.activity, Activity::CutOff);
        state.join(Addition::WebSearch, true);
        assert_eq!(state.due(), None);
    }

    #[test]
    fn a_session_shown_again_keeps_each_text_sent_once_for_up_and_down() {
        let mut state = opened_again(a_prompt_with_a_command());
        state.sent.push("/status".to_owned());
        let mut state = state.for_the_next_session();

        state.show_again(&record(a_prompt_with_a_command()));

        assert!(state.has_conversation());
        assert_eq!(state.sent, ["fix the failing date test", "/status"]);
    }

    #[test]
    fn an_earlier_session_is_picked_on_the_screen_and_then_waited_for() {
        let mut busy = working();
        typed(&mut busy, "/resume");
        assert_eq!(busy.take_key(enter()), None);
        assert_eq!(
            (written(&busy), &busy.screen_action),
            ("/resume".to_owned(), &None)
        );

        // One with no prompt yet can be left for another too.
        let mut state = State::new();
        typed(&mut state, "/resume");
        assert_eq!(state.take_key(enter()), None);
        assert_eq!(state.screen_action.take(), Some(ScreenAction::Sessions));

        let picked = Action::OpenSession("0193f2a1".to_owned());
        assert_eq!(state.open_session("0193f2a1".to_owned()), Some(picked));
        let said = Some("Halter is opening that session.".to_owned());
        assert_eq!(state.note, said);
        typed(&mut state, "go on");
        assert_eq!(state.take_key(enter()), None);
        assert_eq!(state.note, said);

        state.not_replaced("another Halter has it open");
        assert_eq!(
            state.start_says,
            [
                "That session could not be opened, so you are still in this one: another Halter \
                 has it open"
            ]
        );
        assert_eq!(
            state.take_key(enter()),
            Some(Action::Send("go on".to_owned()))
        );
    }

    #[test]
    fn the_report_reads_the_snapshots_only_between_prompts() {
        let missing = |state: &State| {
            let Some(Page::Report(page)) = &state.page else {
                panic!("the report is shown");
            };
            let (lines, _, _) = page.lines(200, &DARK);
            let lines = lines.iter().map(ToString::to_string);
            lines
                .filter_map(|line| Some(line.split_once("are missing, because ")?.1.to_owned()))
                .collect::<Vec<_>>()
        };
        let mut busy = working();
        typed(&mut busy, "/report");
        assert_eq!(busy.take_key(enter()), None);
        assert_eq!(
            missing(&busy),
            ["Halter compares the files only between prompts."]
        );
        assert_eq!(busy.take_key(KeyEvent::from(KeyCode::Esc)), None);
        assert_eq!(busy.page, None);

        let mut state = working();
        state.take_event(prompt_ended(3, "00:10.000"));
        typed(&mut state, "/report");
        assert_eq!(state.take_key(enter()), Some(Action::ReadChanges));
        assert_eq!(missing(&state), ["Halter is still comparing the files."]);
        state.take_event(Event::Changes(Err(FilesUntouched::CheckpointsOff)));
        assert_eq!(missing(&state), ["the session takes no checkpoints."]);
        state.take_event(Event::Changes(Ok(Box::default())));
        assert_eq!(missing(&state), [""; 0]);
        // The first row says that nothing waits, which stands on no line.
        assert_eq!(state.take_key(enter()), None);
        assert!(matches!(state.page, Some(Page::Report(_))));
        assert_eq!(
            state.note.as_deref(),
            Some("This row comes from no one place in the conversation.")
        );
    }

    #[test]
    fn a_row_of_the_report_opens_what_its_line_brought() {
        let record = include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl");
        let lines: Vec<Line> = record
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let mut state = State::new();
        state.show_earlier(&lines);
        let mut at = |seq| {
            state.note = None;
            state.open_conversation_at(seq);
            let item = state.keep_at_top.expect("an item is shown");
            (state.items[item].clone(), state.note.take())
        };
        for (seq, text) in [
            (1, "make the failing test in tests/test_dates.py pass"),
            (26, "run the tests once more"),
        ] {
            let (item, note) = at(seq);
            assert!(
                matches!(&item, Item::Prompt { text: shown, .. } if shown == text),
                "{item:?}"
            );
            assert_eq!(note, None);
        }
        // A rewind took this prompt back, which stood after the end of the second one.
        let (item, note) = at(20);
        assert!(!matches!(item, Item::Prompt { .. }), "{item:?}");
        let note = note.expect("it says so");
        assert!(note.starts_with("A rewind took this out"), "{note}");
    }

    #[test]
    fn a_row_of_the_report_opens_the_part_that_its_step_is_closed_away_in() {
        let mut state = State::new();
        for event in crate::ui::sample::a_run_of_three_parts() {
            state.take_event(event);
        }
        let layout = Layout {
            view: View::Summary,
            spacing: Spacing::Compact,
            picture_hint: None,
            page_key: None,
        };
        let mut shown = |at: Option<u64>| {
            if let Some(seq) = at {
                state.open_conversation_at(seq);
            }
            let rows = all_rows(&mut state, layout);
            rows.lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        let closed = shown(None);
        let has = |rows: &[String], words: &str| rows.iter().any(|row| row.contains(words));
        assert!(!has(&closed, "cat src/report.py"), "{closed:#?}");

        let open = shown(Some(6));
        assert!(has(&open, "cat src/report.py"), "{open:#?}");
        assert!(!has(&open, "± src/dates.py"), "the other parts stay closed");
        // Asked for again, it stays open.
        assert_eq!(shown(Some(6)), open);
        // This one is in sight without the rest of its part.
        let same = shown(Some(18));
        assert_eq!(same, open);
    }

    #[test]
    fn a_prompt_of_more_than_ten_minutes_has_a_short_report_below_it() {
        let after = |ended: &str| {
            let mut state = State::new();
            state.take_event(session_started());
            state.take_event(prompt_started(1, "00:00.000", "fix the dates"));
            state.take_event(turn_started(2, "00:00.010"));
            state.take_event(reply(3, "00:04.000", "Fixed.", 3000));
            state.take_event(prompt_ended(4, ended));
            state
        };
        let notices = |state: &State| {
            let texts = state.items.iter().filter_map(|item| match item {
                Item::Notice { text } => Some(text.clone()),
                _ => None,
            });
            texts.collect::<Vec<_>>()
        };
        assert_eq!(notices(&after("10:00.900")), [""; 0]);
        let live = after("10:01.000");
        let [short] = &notices(&live)[..] else {
            panic!("one short report");
        };
        let lines: Vec<&str> = short.lines().collect();
        assert_eq!(lines.len(), 3, "{short}");
        assert!(
            lines[0].starts_with("The session so far: 10m 1s"),
            "{short}"
        );
        assert_eq!(lines[1], "Nothing needs a look.");
        assert_eq!(
            lines[2],
            "Type /report for all of it, with the files that changed."
        );
        // A session opened again shows the same.
        let mut again = State::new();
        again.show_earlier(&live.lines);
        assert_eq!(notices(&again), notices(&live));
    }

    #[test]
    fn a_new_session_waits_for_the_prompt_to_end_and_needs_one_to_replace() {
        let mut busy = working();
        typed(&mut busy, "/new");
        assert_eq!(busy.take_key(enter()), None);
        assert_eq!(written(&busy), "/new", "the command stays to be run later");
        assert_eq!(
            busy.note.as_deref(),
            Some("Halter is still working. Press esc twice to stop it.")
        );

        let mut unused = State::new();
        unused.take_event(session_started());
        typed(&mut unused, "/new");
        assert_eq!(unused.take_key(enter()), None);
        assert_eq!(
            unused.note.as_deref(),
            Some("This session is new already: it has no prompt yet.")
        );
        typed(&mut unused, "fix the dates");
        let sent = Some(Action::Send("fix the dates".to_owned()));
        assert_eq!(unused.take_key(enter()), sent);

        let mut with_old_settings = State::new();
        with_old_settings.take_event(session_started());
        with_old_settings.settings_changed = true;
        typed(&mut with_old_settings, "/new");
        assert_eq!(
            with_old_settings.take_key(enter()),
            Some(Action::NewSession)
        );
        with_old_settings.not_replaced("policy.toml has an error");
        assert_eq!(
            with_old_settings.start_says,
            [
                "The new session could not start, so you are still in this one: policy.toml has an \
              error"
            ]
        );
        assert!(!with_old_settings.for_the_next_session().settings_changed);
    }

    #[test]
    fn the_next_session_keeps_the_look_and_what_was_written_and_begins_empty() {
        let mut state = starting_new();
        state.sent = vec!["fix the dates".to_owned()];
        state.view = View::Steps;
        state.theme = ThemeName::Light;
        state.bell = Bell::Off;
        state.open_pages = OpenPages::Off;
        state.colour_support = ColourSupport::Sixteen;
        state.background = Shade::Light;
        state.glyphs = Glyphs::Plain;
        state.focus = Focus::Out;
        state.clicks = false;
        typed(&mut state, "and the time zones");

        let mut next = state.for_the_next_session();

        assert_eq!(written(&next), "and the time zones");
        assert_eq!(
            (next.view, next.theme, next.colour_support),
            (View::Steps, ThemeName::Light, ColourSupport::Sixteen)
        );
        assert_eq!(
            (next.background, next.glyphs, next.focus, next.clicks),
            (Shade::Light, Glyphs::Plain, Focus::Out, false)
        );
        assert_eq!((next.bell, next.open_pages), (Bell::Off, OpenPages::Off));
        assert_eq!((next.items.len(), next.prompt_count()), (0, 0));
        assert!(next.meter.is_none() && next.session_totals.is_none());
        let sent = Some(Action::Send("and the time zones".to_owned()));
        assert_eq!(next.take_key(enter()), sent);
        next.activity = Activity::Idle;
        next.take_key(press(KeyCode::Up));
        next.take_key(press(KeyCode::Up));
        assert_eq!(written(&next), "fix the dates");
    }

    #[test]
    fn the_next_session_keeps_the_users_place_among_commands_and_earlier_texts() {
        let mut state = starting_new();
        state.sent = vec!["fix the dates".to_owned(), "add a test".to_owned()];
        state.take_key(press(KeyCode::Up));
        assert_eq!(written(&state), "add a test");
        let mut next = state.for_the_next_session();
        next.take_key(press(KeyCode::Up));
        assert_eq!(written(&next), "fix the dates");

        let mut state = starting_new();
        typed(&mut state, "/s");
        state.take_key(press(KeyCode::Down));
        assert_eq!(state.for_the_next_session().command_list().1, 1);
    }

    #[test]
    fn the_rewind_command_says_why_there_is_nothing_to_choose() {
        let rewind = |state: &mut State| {
            typed(state, "/rewind");
            assert_eq!(state.take_key(enter()), None);
            assert_eq!(state.page, None);
            state.note.clone().expect("a note says why")
        };
        assert_eq!(
            rewind(&mut State::new()),
            "There is no prompt to go back to yet."
        );
        let mut busy = working();
        assert_eq!(
            rewind(&mut busy),
            "Halter is still working. Press esc twice to stop it."
        );
        assert_eq!(busy.text(), "/rewind", "the command stays to be run later");
        assert_eq!(busy.take_key(press(KeyCode::Esc)), None);
        assert!(busy.stop_armed);
        assert_eq!(busy.take_key(press(KeyCode::Esc)), Some(Action::Cancel));
        assert_eq!(busy.text(), "/rewind");
        busy.clear_writing();
        typed(&mut busy, "/diff");
        assert_eq!((busy.take_key(enter()), busy.page.take()), (None, None));
        assert_eq!(busy.text(), "/diff");

        let mut old = State::new();
        let mut lines = rewound_lines(18);
        let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
            panic!("the first line starts the session");
        };
        manifest.schema_version = 2;
        for line in lines {
            old.take_event(Event::Recorded(line));
        }
        assert!(rewind(&mut old).contains("an older Halter started this session"));
    }

    #[test]
    fn each_key_of_the_preview_takes_back_its_part() {
        for (key, kind) in [
            (KeyCode::Enter, RewindKind::FilesAndConversation),
            (KeyCode::Char('c'), RewindKind::Conversation),
            (KeyCode::Char('f'), RewindKind::Files),
        ] {
            let mut state = choosing();
            state.take_key(enter());
            state.take_event(would(Receipt::default()));

            let asked = state.take_key(press(key));

            let to = RewindTo {
                kind,
                ..TO_PROMPT_2
            };
            assert_eq!(asked, Some(Action::Rewind(to)), "{key:?}");
            // It is under way, so a second press asks for no second one.
            assert_eq!(state.take_key(press(key)), None);
        }
    }

    #[test]
    fn a_held_send_key_never_starts_a_rewind_and_never_sends_what_one_gave_back() {
        let start: Timestamp = "2027-01-10T12:00:00Z".parse().expect("a time");
        let after = |milliseconds| start + jiff::SignedDuration::from_millis(milliseconds);
        let mut state = choosing();
        assert!(state.take_key_at(enter(), start).is_some());
        state.take_event(would(Receipt::default()));
        let seen = |state: &mut State, at| match (&mut state.page, &mut state.after_rewind) {
            (Some(Page::Rewind(page)), _) => page.drawn_at(at),
            (_, Some(after)) => _ = after.shown_at.get_or_insert(at),
            _ => panic!("nothing waits"),
        };
        for at in [0, 700, 1400] {
            seen(&mut state, after(at));
            assert_eq!(state.take_key_at(enter(), after(at + 699)), None, "{at}");
        }
        seen(&mut state, after(2100));
        assert_eq!(
            state.take_key_at(enter(), after(3100)),
            Some(Action::Rewind(TO_PROMPT_2))
        );

        for line in rewound_lines(20).split_off(18) {
            state.take_event(Event::Recorded(line));
        }
        let given_back = written(&state);
        assert_eq!(given_back, "also handle leap years");
        assert_eq!(state.take_key_at(enter(), after(3200)), None);
        for at in [3300, 4000, 4700] {
            seen(&mut state, after(at));
            assert_eq!(state.take_key_at(enter(), after(at + 699)), None, "{at}");
        }
        seen(&mut state, after(5400));
        assert_eq!(
            state.take_key_at(enter(), after(6400)),
            Some(Action::Send(given_back))
        );
    }

    #[test]
    fn a_letter_with_alt_never_starts_a_rewind() {
        let mut state = choosing();
        state.take_key(enter());
        state.take_event(would(Receipt::default()));
        for key in [KeyCode::Char('f'), KeyCode::Char('c'), KeyCode::Enter] {
            let with_alt = KeyEvent::new(key, KeyModifiers::ALT);
            assert_eq!(state.take_key(with_alt), None, "{key:?}");
        }
        assert_eq!(
            state.take_key(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT)),
            Some(Action::Rewind(RewindTo {
                kind: RewindKind::Conversation,
                ..TO_PROMPT_2
            }))
        );
    }

    #[test]
    fn typing_after_a_rewind_ends_the_wait_of_the_send_key() {
        let mut state = before_the_rewind(&[]);
        state.take_event(Event::Recorded(rewound_line()));
        let now: Timestamp = "2027-01-10T12:00:00Z".parse().expect("a time");
        state.take_key_at(press(KeyCode::Char('!')), now);
        let text = written(&state);
        assert_eq!(state.take_key_at(enter(), now), Some(Action::Send(text)));
    }

    #[test]
    fn a_rewind_that_cannot_be_undone_says_so_and_one_that_can_does_not() {
        let said = |snapshot: Option<&str>| {
            let mut line = rewound_line();
            let Entry::Rewound {
                workspace_after, ..
            } = &mut line.entry
            else {
                panic!("the line is a rewind");
            };
            *workspace_after = snapshot.map(str::to_owned);
            let mut state = before_the_rewind(&[]);
            state.take_event(Event::Recorded(line));
            state.items.last().cloned()
        };
        assert_eq!(
            said(None),
            Some(Item::Notice {
                text: NO_UNDO.to_owned()
            })
        );
        assert!(matches!(said(Some("a")), Some(Item::Rewound { .. })));
    }

    #[test]
    fn i_asks_again_with_the_files_of_a_cut_off_command_and_back() {
        let mut state = choosing();
        state.take_key(enter());
        state.take_event(would(Receipt::default()));
        assert_eq!(state.take_key(press(KeyCode::Char('i'))), None);
        state.take_key(press(KeyCode::Esc));
        state.take_key(enter());
        state.take_event(would(left_by_a_cut_off_command()));

        let with = RewindTo {
            include: Include {
                interrupted: true,
                job_changes: false,
            },
            ..TO_PROMPT_2
        };
        let i = press(KeyCode::Char('i'));
        assert_eq!(state.take_key(i), Some(Action::PreviewRewind(with)));
        // The answer to the first question comes late and says nothing about this one.
        state.take_event(would(left_by_a_cut_off_command()));
        assert_eq!(state.take_key(enter()), None);
        state.take_event(Event::RewindPreview {
            to: with,
            receipt: Box::default(),
        });
        assert_eq!(state.take_key(i), Some(Action::PreviewRewind(TO_PROMPT_2)));
        state.take_event(would(left_by_a_cut_off_command()));
        state.take_key(i);
        state.take_event(Event::RewindPreview {
            to: with,
            receipt: Box::default(),
        });
        assert_eq!(state.take_key(enter()), Some(Action::Rewind(with)));
    }

    #[test]
    fn d_reads_what_changes_in_each_file_and_then_shows_it() {
        let file = RestoredPath {
            beside_jobs: Vec::new(),
            path: "src/dates.py".to_owned(),
            action: RestoreAction::ContentsPutBack,
        };
        let read = |differences| Event::RewindDifferences {
            to: TO_PROMPT_2,
            differences,
        };
        let mut state = choosing();
        state.take_key(enter());
        state.take_event(would(Receipt {
            restored: vec![file],
            ..Receipt::default()
        }));
        let d = press(KeyCode::Char('d'));
        let ask = Some(Action::ReadDifferences(TO_PROMPT_2));
        assert_eq!(state.take_key(d), ask);
        state.take_event(read(Err(CheckpointFailure::TimedOut)));
        assert_eq!(state.screen_action, None);

        assert_eq!(state.take_key(d), ask);
        let differences = Box::new(FileDifferences {
            files: Vec::new(),
            more: 1,
        });
        state.take_event(read(Ok(differences.clone())));
        let place = "before prompt 2".to_owned();
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Differences { place, differences })
        );
        // An answer nobody asked for opens nothing.
        state.take_event(read(Ok(Box::default())));
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn with_no_file_to_put_back_only_the_conversation_can_be_taken_back() {
        let conversation = Some(Action::Rewind(RewindTo {
            kind: RewindKind::Conversation,
            ..TO_PROMPT_2
        }));
        for answer in [
            would(Receipt {
                files_untouched: Some(FilesUntouched::CheckpointsOff),
                ..Receipt::default()
            }),
            Event::RewindRefused {
                to: TO_PROMPT_2,
                why: RewindRefused::Files(FilesUntouched::SnapshotGone),
            },
        ] {
            let mut state = choosing();
            state.take_key(enter());
            state.take_event(answer);
            assert_eq!(state.take_key(press(KeyCode::Char('f'))), None);
            assert_eq!(state.take_key(enter()), conversation);
        }
        let mut state = choosing();
        state.take_key(enter());
        state.take_event(Event::RewindRefused {
            to: TO_PROMPT_2,
            why: RewindRefused::NotATarget(8),
        });
        for key in [KeyCode::Enter, KeyCode::Char('c'), KeyCode::Char('f')] {
            assert_eq!(state.take_key(press(key)), None, "{key:?}");
        }
    }

    #[test]
    fn esc_goes_back_from_the_preview_to_the_same_place_and_then_closes() {
        let mut state = choosing();
        state.take_key(press(KeyCode::Down));
        let on_the_second = rewind_page(&state).clone();
        state.take_key(enter());
        state.page_top = 3;
        state.take_key(press(KeyCode::Esc));
        assert_eq!(*rewind_page(&state), on_the_second);
        assert_eq!(state.page_top, 0);
        // An answer that comes after the user went back opens nothing.
        state.take_event(would(Receipt::default()));
        assert_eq!(*rewind_page(&state), on_the_second);
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.page, None);
        assert!(!state.rewind_armed);
    }

    #[test]
    fn the_page_closes_when_the_rewind_is_done_and_stays_with_the_reason_when_it_is_not() {
        let mut state = choosing();
        state.take_key(enter());
        state.take_event(would(Receipt::default()));
        state.take_key(enter());
        let refused = Event::RewindRefused {
            to: TO_PROMPT_2,
            why: RewindRefused::Files(FilesUntouched::SnapshotGone),
        };
        state.take_event(refused.clone());
        assert!(matches!(
            state.take_key(press(KeyCode::Char('c'))),
            Some(Action::Rewind(_))
        ));
        for line in rewound_lines(20).split_off(18) {
            state.take_event(Event::Recorded(line));
        }
        assert_eq!(state.page, None);
        assert!(matches!(state.items.last(), Some(Item::Rewound { .. })));
    }

    #[test]
    fn a_rewind_whose_page_was_closed_says_why_it_failed_and_lets_no_other_begin() {
        let refused = Event::RewindRefused {
            to: TO_PROMPT_2,
            why: RewindRefused::Files(FilesUntouched::SnapshotGone),
        };
        let mut state = choosing();
        state.take_key(enter());
        state.take_key(press(KeyCode::Esc));
        state.take_key(press(KeyCode::Esc));
        // Only what it would do was asked, and nobody waits for that any more.
        state.take_event(refused.clone());
        assert_eq!(state.note, None);

        let mut state = choosing();
        state.take_key(enter());
        state.take_event(would(Receipt::default()));
        state.take_key(enter());
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.page, None);
        state.take_key(press(KeyCode::Esc));
        state.take_key(press(KeyCode::Esc));
        assert_eq!(state.page, None);
        assert_eq!(
            state.note.as_deref(),
            Some("Halter is still busy with the last rewind.")
        );

        state.take_event(refused);
        let note = state.note.take().expect("the reason is shown");
        assert!(note.contains("no longer has the snapshots"), "{note}");
        assert!(!note.contains("keeps its model"), "{note}");
        state.take_key(press(KeyCode::Esc));
        state.take_key(press(KeyCode::Esc));
        assert!(state.page.is_some());
    }

    #[test]
    fn a_prompt_that_was_cut_off_can_be_rewound_from_its_bar() {
        let mut state = State::new();
        state.show_earlier(&rewound_lines(13));
        let r = press(KeyCode::Char('r'));
        let now: Timestamp = "2027-01-10T12:00:00Z".parse().expect("a time");
        // Before the bar has settled, the key may belong to text typed at it.
        assert_eq!(state.take_key_at(r, now), None);
        assert_eq!(state.page, None);
        state.take_key(r);
        assert_eq!(
            state.take_key(enter()),
            Some(Action::PreviewRewind(TO_PROMPT_2))
        );
        state.take_event(would(Receipt::default()));
        assert!(state.cut_off.is_some());

        assert_eq!(state.take_key(enter()), Some(Action::Rewind(TO_PROMPT_2)));

        assert!(state.cut_off.is_none());
        assert_eq!(state.activity, Activity::Idle);
    }

    #[test]
    fn a_cut_off_prompt_is_not_carried_on_with_a_model_that_may_not_be_used() {
        let mut state = State::new();
        state.show_earlier(&rewound_lines(13));
        state.hold_prompts(Some(HeldPrompts::NotLocal {
            why: "example-1 runs elsewhere".to_owned(),
        }));
        state.screen_action = None;
        state.note = None;
        assert_eq!(state.take_key(enter()), None);
        assert!(state.cut_off.is_some());
        let note = state.note.clone().unwrap();
        assert!(note.contains("example-1 runs elsewhere"), "{note}");

        // The other keys of the bar need no model.
        assert_eq!(state.take_key(press(KeyCode::Char('r'))), None);
        assert!(state.page.is_some());
    }

    #[test]
    fn a_held_r_and_control_r_leave_the_cut_off_bar_as_it_is() {
        let mut state = State::new();
        state.show_earlier(&rewound_lines(13));
        let shown: Timestamp = "2027-01-10T12:00:00Z".parse().expect("a time");
        let after = |milliseconds| shown + jiff::SignedDuration::from_millis(milliseconds);
        let bar = state.cut_off.as_mut().expect("a bar");
        bar.open = true;
        bar.drawn_at(shown);
        let r = press(KeyCode::Char('r'));

        assert_eq!(state.take_key_at(r, after(400)), None);
        // The bar has been there long enough, but not since the last `r`.
        assert_eq!(state.take_key_at(r, after(600)), None);
        assert_eq!(state.page, None);

        assert_eq!(state.take_key(control('r')), None);
        assert_eq!(state.page, None);
        assert!(state.cut_off.is_some());
    }

    #[test]
    fn control_c_closes_the_rewind_page_and_does_what_it_always_does() {
        let mut state = choosing();
        assert_eq!(state.take_key(control('c')), None);
        assert_eq!(state.page, None);
        assert!(state.quit_armed);
    }

    #[test]
    fn a_rewind_keeps_what_is_being_written_and_the_notices_from_the_start() {
        let mut state = before_the_rewind(&["The sandbox is off."]);
        typed(&mut state, "and now");

        state.take_event(Event::Recorded(rewound_line()));
        state.take_event(Event::Recorded(rewound_line()));

        assert_eq!(written(&state), "and now");
        let notices = state
            .items
            .iter()
            .filter(|item| matches!(item, Item::Notice { text } if text == "The sandbox is off."));
        assert_eq!(notices.count(), 1);
    }

    #[test]
    fn a_command_that_waits_for_a_rewind_makes_room_for_the_prompt_that_was_taken_back() {
        let mut state = before_the_rewind(&[]);
        state.rewinding = Some(TO_PROMPT_2);
        typed(&mut state, "/rewind");
        assert_eq!(state.take_key(enter()), None);
        assert_eq!(written(&state), "/rewind");

        state.take_event(Event::Recorded(rewound_line()));

        assert_eq!(written(&state), "also handle leap years");

        let mut state = before_the_rewind(&[]);
        state.rewinding = Some(TO_PROMPT_2);
        typed(&mut state, "/rewind");
        assert_eq!(state.take_key(enter()), None);
        state.take_paste(" and more");
        state.take_event(Event::Recorded(rewound_line()));
        assert_eq!(written(&state), "/rewind and more", "pasted text stays");
    }

    #[test]
    fn a_rewind_of_the_files_alone_keeps_the_conversation() {
        let mut state = before_the_rewind(&[]);
        let shown = state.items.to_vec();
        let mut line = rewound_line();
        line.parent = Some(18);
        let Entry::Rewound { kind, .. } = &mut line.entry else {
            panic!("line 19 is a rewind");
        };
        *kind = RewindKind::Files;

        state.take_event(Event::Recorded(line));

        assert_eq!(state.items[..shown.len()], shown);
        assert!(matches!(state.items[shown.len()..], [Item::Rewound { .. }]));
        assert_eq!(written(&state), "");
    }

    #[test]
    fn a_rewind_keeps_the_boundary() {
        let mut state = before_the_rewind(&[]);
        state.boundary = Some(os_boundary());

        state.take_event(Event::Recorded(rewound_line()));

        assert_eq!(state.boundary, Some(os_boundary()));
    }

    #[test]
    fn a_rewind_past_a_switch_of_the_mode_does_not_take_it_back() {
        let mut lines = rewound_lines(20);
        let rewind = lines.remove(19);
        let on_the_path = lines
            .iter_mut()
            .find(|line| matches!(line.entry, Entry::TurnStarted { .. }));
        // The path that the rewind goes back along holds an older switch.
        on_the_path.unwrap().entry = Entry::SessionChanged(Box::new(SessionChange {
            when_asked: Some(WhenAsked::Ask),
            ..SessionChange::default()
        }));
        let mut state = State::new();
        for line in lines {
            state.take_event(Event::Recorded(line));
        }
        state.switch_who_answers(WhenAsked::Review);

        state.take_event(Event::Recorded(rewind));

        assert_eq!(state.who_answers_switched(), Some(WhenAsked::Review));
    }

    #[test]
    fn a_rewind_back_to_a_cut_off_prompt_asks_what_to_do_with_it() {
        // The branch that the first rewind left ends while its command runs.
        let mut lines = rewound_lines(20);
        let running = 12;
        assert!(matches!(
            lines[running].entry,
            Entry::ToolCallStarted { .. }
        ));
        lines.drain(running + 1..19);
        lines[running + 1].seq = 13;
        let mut back = lines[running + 1].clone();
        back.seq = 14;
        back.parent = Some(12);
        let Entry::Rewound { target, .. } = &mut back.entry else {
            panic!("the last line is a rewind");
        };
        *target = 12;
        let mut state = State::new();
        state.show_earlier(&lines);
        assert_eq!(state.activity, Activity::Idle);

        state.take_event(Event::Recorded(back));

        assert_eq!(state.activity, Activity::CutOff);
        let cut_off = state.cut_off.as_ref().expect("the bar is there");
        assert!(cut_off.open);
        assert_eq!(cut_off.last_line, lines[running].ts);
        assert!(matches!(cut_off.doing, Some(Doing::Command(_))));
        assert_eq!(written(&state), "");
        // 11 seconds of the first prompt, and 5 of this one up to its last line.
        assert_eq!(state.seconds_run(), 16);
        let mut ended = rewound_lines(18).remove(17);
        ended.seq = 15;
        ended.parent = Some(14);
        ended.ts = "2027-01-12T10:00:00Z".parse().expect("a made-up time");
        state.take_event(Event::Recorded(ended));
        let Some(Item::End { seconds, .. }) = state.items.last() else {
            panic!("the prompt ended: {:?}", state.items.last());
        };
        assert_eq!(*seconds, 5);
    }

    #[test]
    fn a_rewind_to_before_the_first_prompt_still_shows_what_it_did() {
        let mut state = before_the_rewind(&[]);
        let first = rewound_lines(20)
            .iter()
            .find(|line| matches!(line.entry, Entry::PromptStarted { .. }))
            .and_then(|line| line.parent);
        let mut line = rewound_line();
        line.parent = first;
        let Entry::Rewound { target, .. } = &mut line.entry else {
            panic!("line 19 is a rewind");
        };
        *target = first.expect("the first prompt has a line before it");

        state.take_event(Event::Recorded(line));

        assert!(matches!(state.items[..], [Item::Rewound { .. }]));
        assert!(state.has_conversation());
        assert!(!State::new().has_conversation());
    }

    #[test]
    fn a_prompt_that_never_ended_waits_for_the_user() {
        // After the prompt's line, while a model call waits, and while the command runs.
        for count in [2, 3, 5] {
            let mut state = cut_after(count);

            assert_eq!(state.activity, Activity::CutOff, "after {count} lines");
            assert!(!state.runs(), "after {count} lines");
            // The bar tells how long ago the prompt was cut off.
            assert!(state.counting(), "after {count} lines");
            assert_eq!(state.take_key(press(KeyCode::Esc)), None);
            assert_eq!(state.take_key(press(KeyCode::Esc)), None);
            assert_eq!(state.take_key(control('c')), None);
            assert_eq!(state.take_key(control('c')), Some(Action::Quit));
        }
    }

    #[test]
    fn the_send_key_carries_a_cut_off_prompt_on_and_s_twice_ends_it() {
        for (key, action) in [
            (KeyCode::Enter, Action::CarryOn),
            (KeyCode::Char('s'), Action::Cancel),
            (KeyCode::Char('S'), Action::Cancel),
        ] {
            let mut state = cut_after(5);
            state.scrolled_to = Some(3);
            if action == Action::Cancel {
                assert_eq!(state.take_key(press(KeyCode::Char('s'))), None);
            }

            assert_eq!(state.take_key(press(key)), Some(action));

            assert_eq!(state.cut_off, None);
            assert_eq!(state.activity, Activity::Working);
            assert_eq!(state.scrolled_to, None);
            // The next key acts on the running prompt.
            assert_eq!(state.take_key(control('c')), Some(Action::Cancel));
        }
    }

    #[test]
    fn nothing_is_written_while_a_cut_off_prompt_waits_but_views_and_leaving_work() {
        let mut state = cut_after(5);
        typed(&mut state, "/quit");
        state.take_paste("s");
        for key in [
            press(KeyCode::Up),
            press(KeyCode::Tab),
            control('j'),
            control('g'),
            control('s'),
        ] {
            assert_eq!(state.take_key(key), None);
        }
        assert_eq!(state.text(), "");
        assert_eq!(state.screen_action, None);
        assert_ne!(state.cut_off, None);

        state.take_key(control('s'));
        assert_eq!(
            state.note.as_deref(),
            Some("There is no picture and no page to open yet.")
        );
        state.take_key(control('o'));
        assert_eq!(state.view, View::Steps);
        state.take_key(control('t'));
        assert_eq!(state.screen_action, Some(ScreenAction::Pager));
        state.take_key(press(KeyCode::Char('?')));
        assert_eq!(state.page, Some(Page::Keys));
        // The page's own keys work, and closing it chooses nothing.
        assert_eq!(
            state.take_key_at(press(KeyCode::Enter), at("50:00.000")),
            None
        );
        assert_eq!(state.page, None);
        assert_ne!(state.cut_off, None);
        assert_eq!(state.take_key(control('d')), Some(Action::Quit));
    }

    #[test]
    fn the_choice_about_a_cut_off_prompt_waits_until_the_bar_has_been_seen() {
        let mut state = cut_after(5);
        let enter = || press(KeyCode::Enter);
        assert_eq!(state.take_key_at(enter(), at("50:00.000")), None);
        // Leaving needs no wait.
        let quit = state.take_key_at(control('d'), at("50:00.000"));
        assert_eq!(quit, Some(Action::Quit));

        state.take_event(session_resumed(5, "50:00.000", &serde_json::json!({})));
        let cut_off = state.cut_off.as_mut().expect("the prompt still waits");
        cut_off.drawn_at(at("50:01.000"));

        assert_eq!(state.take_key_at(enter(), at("50:01.900")), None);
        let held = state.take_key_at(enter(), at("50:02.100"));
        assert_eq!(held, None, "an early press begins the wait again");
        let cut_off = state.cut_off.as_mut().expect("the prompt still waits");
        cut_off.drawn_at(at("50:02.200"));
        let carried_on = state.take_key_at(enter(), at("50:03.200"));
        assert_eq!(carried_on, Some(Action::CarryOn));
    }

    #[test]
    fn text_typed_at_the_bar_chooses_nothing() {
        let mut state = cut_after(5);
        state.take_event(session_resumed(5, "50:00.000", &serde_json::json!({})));
        let seen_at = |state: &mut State, time: &str| {
            state
                .cut_off
                .as_mut()
                .expect("it still waits")
                .drawn_at(at(time));
        };
        seen_at(&mut state, "50:00.000");

        for (index, letter) in "ssh in, sort the class sss".chars().enumerate() {
            let now = format!("50:1{}.{}00", index / 10, index % 10);
            let key = press(KeyCode::Char(letter));
            assert_eq!(state.take_key_at(key, at(&now)), None, "{letter} at {now}");
            seen_at(&mut state, &now);
        }

        // Enter right after the text is the text's, and one after a pause is a choice.
        let enter = || press(KeyCode::Enter);
        assert_eq!(state.take_key_at(enter(), at("50:12.600")), None);
        seen_at(&mut state, "50:12.700");
        let chosen = state.take_key_at(enter(), at("50:13.700"));
        assert_eq!(chosen, Some(Action::CarryOn));
    }

    #[test]
    fn the_stop_key_with_control_held_neither_asks_nor_ends() {
        let mut state = cut_after(5);
        state.take_event(session_resumed(5, "50:00.000", &serde_json::json!({})));
        let mut seconds = 0..;
        let mut press_a_second_later = |key: KeyEvent| {
            let now = format!("50:0{}.000", seconds.next().unwrap());
            if let Some(cut_off) = &mut state.cut_off {
                cut_off.drawn_at(at(&now));
            }
            let later = at(&now) + SignedDuration::from_millis(900);
            let action = state.take_key_at(key, later);
            let armed = state.cut_off.as_ref().is_some_and(|bar| bar.stop_armed);
            (action, armed)
        };

        assert_eq!(press_a_second_later(control('s')), (None, false));
        assert_eq!(
            press_a_second_later(press(KeyCode::Char('s'))),
            (None, true)
        );
        assert_eq!(press_a_second_later(control('s')), (None, false));
    }

    #[test]
    fn a_second_stop_key_counts_once_the_bar_has_asked_for_it() {
        let mut state = cut_after(5);
        state.take_event(session_resumed(5, "50:00.000", &serde_json::json!({})));
        let press_at = |state: &mut State, time: &str| {
            let ended = state.take_key_at(press(KeyCode::Char('s')), at(time));
            if let Some(cut_off) = &mut state.cut_off {
                cut_off.drawn_at(at(time));
            }
            ended
        };
        assert_eq!(press_at(&mut state, "50:00.000"), None);
        assert_eq!(press_at(&mut state, "50:01.000"), None);
        assert!(state.cut_off.as_ref().is_some_and(|bar| bar.stop_armed));
        assert_eq!(press_at(&mut state, "50:01.400"), None);
        assert_eq!(press_at(&mut state, "50:01.800"), None);
        assert_eq!(press_at(&mut state, "50:02.300"), Some(Action::Cancel));
    }

    #[test]
    fn a_paste_or_an_early_send_key_after_the_stop_key_chooses_nothing() {
        let bar = |state: &State| state.cut_off.clone().expect("the prompt still waits");
        let mut state = cut_after(5);
        state.take_event(session_resumed(5, "50:00.000", &serde_json::json!({})));
        state.cut_off.as_mut().unwrap().drawn_at(at("50:00.000"));
        state.take_key_at(press(KeyCode::Char('s')), at("50:01.000"));
        state.cut_off.as_mut().unwrap().drawn_at(at("50:01.000"));
        assert!(bar(&state).stop_armed);

        assert_eq!(
            state.take_key_at(press(KeyCode::Enter), at("50:01.100")),
            None
        );
        assert!(!bar(&state).stop_armed);

        state.take_key_at(press(KeyCode::Char('s')), at("50:02.000"));
        state.cut_off.as_mut().unwrap().drawn_at(at("50:02.000"));
        state.take_paste("use the standard library");
        assert!(!bar(&state).stop_armed);
        assert_eq!(
            state.take_key_at(press(KeyCode::Enter), at("50:10.000")),
            None
        );
    }

    #[test]
    fn a_key_between_two_stop_keys_keeps_the_cut_off_prompt() {
        for between in [press(KeyCode::Esc), control('o'), press(KeyCode::PageUp)] {
            let mut state = cut_after(5);
            state.take_key(press(KeyCode::Char('s')));
            state.take_key(between);
            assert_eq!(state.take_key(press(KeyCode::Char('s'))), None);
        }
    }

    #[test]
    fn the_bar_knows_what_the_prompt_was_doing_when_it_was_cut_off() {
        let command = || Doing::Command("python3 tests/test_dates.py".to_owned());
        for (count, doing, last_line) in [
            (2, None, "00:00.000"),
            (3, Some(Doing::ModelCall), "00:00.010"),
            (4, None, "00:01.000"),
            (5, Some(command()), "00:01.010"),
            (6, None, "00:02.000"),
        ] {
            let mut events = a_prompt_with_a_command();
            events.truncate(count);
            // Opened once before, and closed with nothing chosen.
            events.push(session_resumed(
                count as u64,
                "30:00.000",
                &serde_json::json!({}),
            ));
            events.push(job_cut_off(count as u64 + 1, "30:00.001"));

            let cut_off = opened_again(events).cut_off.expect("the prompt is cut off");

            assert_eq!(cut_off.doing, doing, "after {count} lines");
            assert_eq!(cut_off.number, 1);
            assert_eq!(cut_off.last_line, at(last_line), "after {count} lines");
        }
        assert_eq!(opened_again(a_prompt_with_a_command()).cut_off, None);

        for (retry_in_ms, doing) in [(Some(2000), Some(Doing::ModelCall)), (None, None)] {
            let mut events = a_prompt_with_a_command();
            events.truncate(3);
            events.push(line(
                3,
                "00:02.000",
                "model_call_failed",
                serde_json::json!({
                    "turn": 1,
                    "attempt": 1,
                    "failure": {"kind": "overloaded"},
                    "retry_in_ms": retry_in_ms,
                    "usage": null,
                    "cost_usd": null
                }),
            ));
            events.push(job_cut_off(4, "30:00.000"));
            let cut_off = opened_again(events).cut_off.expect("the prompt is cut off");
            assert_eq!(cut_off.doing, doing);
        }

        let edit = serde_json::json!({"path": "src/dates.py", "old_text": "31", "new_text": "30"});
        let state = opened_again(vec![
            session_started(),
            prompt_started(1, "00:00.000", "fix the dates"),
            crate::ui::sample::edit_started(2, "00:01.000", "call_1", &edit, (None, "0")),
        ]);
        let doing = state.cut_off.and_then(|cut_off| cut_off.doing);
        assert_eq!(doing, Some(Doing::Edit("src/dates.py".to_owned())));
    }

    #[test]
    fn a_message_after_a_cut_off_prompt_was_carried_on_joins_it() {
        let mut state = cut_after(5);
        state.take_event(session_resumed(5, "10:00.000", &serde_json::json!({})));
        state.take_key(press(KeyCode::Enter));
        typed(&mut state, "try again");

        let sent = state.take_key(press(KeyCode::Enter));

        assert_eq!(sent, Some(Action::Send("try again".to_owned())));
        assert_eq!(state.waiting.len(), 1);
        state.take_event(line(
            6,
            "10:01.000",
            "user_message",
            serde_json::json!({"prompt": 1, "text": "try again"}),
        ));
        state.take_event(turn_started(7, "10:01.010"));
        assert_eq!(state.waiting, []);
        assert_eq!(
            state.items.last(),
            Some(&Item::Message {
                text: "try again".to_owned(),
                files: Vec::new(),
            })
        );
    }

    #[test]
    fn a_message_not_read_before_the_cut_still_waits() {
        let mut events = a_prompt_with_a_command();
        events.truncate(5);
        events.push(line(
            5,
            "00:01.500",
            "user_message",
            serde_json::json!({"prompt": 1, "text": "use python3"}),
        ));

        let state = opened_again(events);

        assert_eq!(
            state.waiting,
            [Waiting {
                text: "use python3".to_owned(),
                files: Vec::new(),
                recorded: true
            }]
        );
        assert_eq!(state.sent, ["fix the failing date test", "use python3"]);
    }

    #[test]
    fn the_time_a_session_was_closed_or_waited_for_the_user_is_not_the_prompts() {
        let mut events = a_prompt_with_a_command();
        events.truncate(3);
        events.extend([
            session_resumed(3, "30:00.010", &serde_json::json!({})),
            job_cut_off(4, "30:00.020"),
            turn_started(5, "40:00.010"),
            reply(6, "40:01.010", "Done.", 0),
            prompt_ended(7, "40:05.010"),
        ]);

        let state = opened_again(events);

        let Some(Item::End { seconds, .. }) = state.items.last() else {
            panic!("the prompt ended");
        };
        assert_eq!(*seconds, 5);
    }

    /// Carries on the cut-off prompt of a session that was opened again under a boundary that
    /// lets commands reach `pypi.org`.
    fn carry_on(state: &mut State) {
        let mut boundary = os_boundary();
        boundary.allowed_hosts = vec!["pypi.org".to_owned()];
        state.take_event(session_resumed(
            5,
            "10:00.000",
            &serde_json::json!({"boundary": boundary}),
        ));
        // The session takes no answer before the prompt is carried on.
        assert_eq!(state.question, None);
        assert_eq!(state.take_key(press(KeyCode::Enter)), Some(Action::CarryOn));
    }

    #[test]
    fn a_question_open_at_the_cut_comes_back_once_the_prompt_is_carried_on() {
        let mut live = working();
        stop_a_command(&mut live);
        let mut lines = std::mem::take(&mut live.lines);
        let mut state = State::new();
        state.show_earlier(&lines);
        let doing = state
            .cut_off
            .as_ref()
            .and_then(|cut_off| cut_off.doing.clone());
        let command = "terraform destroy -auto-approve".to_owned();
        assert_eq!(doing, Some(Doing::Question(command)));

        carry_on(&mut state);

        let question = state.question.expect("the question is open again");
        assert_eq!(question.call_id, "call_7");
        assert_eq!(question.command, "terraform destroy -auto-approve");
        assert!(question.finding.contains("terraform destroy"));
        assert!(question.reach.contains("pypi.org"), "{}", question.reach);

        // One about hosts closes with its command, so it does not come back.
        let Some(Entry::ApprovalRequested { question, .. }) =
            lines.last_mut().map(|line| &mut line.entry)
        else {
            panic!("the last line is the question");
        };
        *question =
            serde_json::from_value(serde_json::json!({"kind": "hosts", "hosts": ["example.org"]}))
                .unwrap();
        let mut state = State::new();
        state.show_earlier(&lines);
        carry_on(&mut state);
        assert_eq!(state.question, None);
    }

    #[test]
    fn a_cut_off_prompt_that_is_ended_asks_its_question_no_more() {
        let mut live = working();
        stop_a_command(&mut live);
        let mut state = State::new();
        state.show_earlier(&live.lines);

        state.take_key(press(KeyCode::Char('s')));
        let ended = state.take_key(press(KeyCode::Char('s')));

        assert_eq!(ended, Some(Action::Cancel));
        assert_eq!(state.question, None);
    }

    #[test]
    fn a_cut_off_prompt_counts_in_the_sessions_totals_and_time() {
        let ended = opened_again(a_prompt_with_a_command());
        let Some(Item::End { seconds, .. }) = ended.items.last() else {
            panic!("the prompt ended");
        };
        assert_eq!(ended.seconds_run(), *seconds);
        assert_eq!(State::new().session_totals, None);

        let mut state = cut_after(6);

        let totals = state.session_totals.expect("the session used something");
        assert_eq!(totals.turns, 1);
        assert!(totals.usage.input_tokens > 0);
        assert_eq!(state.seconds_run(), 2);
        // The time no process had the session open is not the prompt's.
        state.take_event(session_resumed(6, "50:00.000", &serde_json::json!({})));
        assert_eq!(state.seconds_run(), 2);
    }

    #[test]
    fn a_note_from_opening_stays_until_a_session_opened_again_takes_its_first_step() {
        let mut state = cut_after(3);
        state.use_settings(Settings::default(), Some("ui.toml is damaged".to_owned()));

        state.take_event(session_resumed(3, "50:00.000", &serde_json::json!({})));
        assert_eq!(state.note.as_deref(), Some("ui.toml is damaged"));

        state.take_event(turn_started(4, "50:01.000"));
        assert_eq!(state.note, None);
    }

    #[test]
    fn hosts_allowed_and_a_boundary_changed_before_are_named_in_later_questions() {
        let mut boundary = os_boundary();
        boundary.allowed_hosts = vec!["pypi.org".to_owned()];
        let mut events = vec![
            session_started(),
            prompt_started(1, "00:00.000", "deploy"),
            turn_started(2, "00:00.010"),
            line(
                3,
                "00:02.000",
                "approval_requested",
                serde_json::json!({
                    "call_id": "call_6",
                    "input_sha256": "a".repeat(64),
                    "question": {"kind": "hosts", "hosts": ["metrics.example.org"]}
                }),
            ),
            line(
                4,
                "00:03.000",
                "approval_decided",
                serde_json::json!({
                    "call_id": "call_6",
                    "decision": "allowed",
                    "decided_by": "person",
                    "waited_ms": 1000
                }),
            ),
            prompt_ended(5, "00:04.000"),
            session_resumed(6, "10:00.000", &serde_json::json!({"boundary": boundary})),
        ];

        let mut state = opened_again(events.clone());
        state.take_event(prompt_started(7, "10:01.000", "again"));
        stop_a_command(&mut state);

        let reach = state.question.expect("the gate asks").reach;
        assert!(reach.contains("metrics.example.org"), "{reach}");
        assert!(reach.contains("pypi.org"), "{reach}");

        let mut changed = opened_again(events.clone());
        changed.policy_hosts_are(vec!["api.example".to_owned()]);
        changed.take_event(prompt_started(7, "10:01.000", "again"));
        stop_a_command(&mut changed);
        let reach = changed.question.expect("the gate asks").reach;
        assert!(reach.contains("api.example"), "{reach}");
        assert!(!reach.contains("pypi.org"), "{reach}");

        let mut taken_back = opened_again(events.clone());
        taken_back.take_event(line(
            7,
            "10:00.500",
            "session_changed",
            serde_json::json!({"hosts_taken_back": ["metrics.example.org"]}),
        ));
        taken_back.take_event(prompt_started(8, "10:01.000", "again"));
        stop_a_command(&mut taken_back);
        let reach = taken_back.question.expect("the gate asks").reach;
        assert!(!reach.contains("metrics.example.org"), "{reach}");

        // A later process under line 0's own boundary names none in its line.
        events.push(session_resumed(7, "20:00.000", &serde_json::json!({})));
        let state = opened_again(events);
        assert_eq!(state.boundary, state.first_boundary);
    }

    #[test]
    fn a_skill_is_a_command_only_while_it_is_on() {
        let offered = |name: &str| OfferedSkill {
            name: name.to_owned(),
            description: "Any.".to_owned(),
            from: halter_core::extensions::SkillPlace::Home,
            pin_sha256: "77aa".to_owned(),
        };
        let command = |name: &str, says: &str| SkillCommand::new(name, "Any.", says);
        let mut state = State::new();
        state.skills = vec![command("notes", "Old."), command("pdf", "Old.")];

        let told = state.skill_is_off(offered("pdf"));
        assert_eq!(state.skills, [command("notes", "Old.")]);
        assert!(!state.skills_switched()["pdf"].is_on);
        let switched = SwitchedSkill {
            skill: offered("pdf"),
            on: false,
        };
        let change = SessionChange {
            skills: vec![switched],
            ..SessionChange::default()
        };
        assert_eq!(told, Action::Change(change));

        state.skill_is_on(offered("pdf"), Some(command("pdf", "New.")));
        state.skill_is_on(offered("notes"), None);
        assert_eq!(state.skills, [command("pdf", "New.")]);
        let switched: Vec<_> = state.skills_switched().values().collect();
        assert!(switched.iter().all(|skill| skill.is_on), "{switched:?}");
        assert_eq!(switched.len(), 2);
    }

    #[test]
    fn the_servers_that_are_off_are_the_records_with_what_was_switched_since() {
        let mut state = opened_again(vec![
            session_started(),
            line(
                1,
                "00:00.000",
                "session_changed",
                serde_json::json!({"servers": {"docs": false, "github": false}}),
            ),
        ]);

        let told = state.switch_server("github", true);
        state.switch_server("wiki", false);

        let off: Vec<String> = state.servers_off().into_iter().collect();
        assert_eq!(off, ["docs", "wiki"]);
        assert_eq!(
            told,
            Action::Change(SessionChange {
                servers: [("github".to_owned(), true)].into(),
                ..SessionChange::default()
            })
        );
    }

    #[test]
    fn a_hook_is_as_the_user_switched_it_last_since_the_session_was_opened() {
        let hook = |program: &str| SetHook {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec![program.to_owned()],
            pin_sha256: "a".repeat(64),
        };
        let [guard, check, format, other] =
            ["/opt/guard", "/opt/check", "/opt/format", "/opt/other"].map(hook);
        let hooks = serde_json::json!([
            { "hook": &guard, "on": false },
            { "hook": &check, "on": false },
        ]);
        let changed = line(
            1,
            "00:00.000",
            "session_changed",
            serde_json::json!({ "hooks": hooks }),
        );
        let mut state = opened_again(vec![session_started(), changed.clone()]);
        assert_eq!(state.hook_switched(&check), None);
        state.take_event(changed);

        let told = state.switch_hook(guard.clone(), true);
        state.switch_hook(format.clone(), false);

        let switched = [&guard, &check, &format, &other].map(|hook| state.hook_switched(hook));
        assert_eq!(switched, [Some(true), Some(false), Some(false), None]);
        let hooks = vec![SwitchedHook {
            hook: guard,
            on: true,
        }];
        assert_eq!(
            told,
            Action::Change(SessionChange {
                hooks,
                ..SessionChange::default()
            })
        );
    }

    #[test]
    fn a_page_that_the_session_read_is_text_from_outside() {
        let mut state = State::new();
        for (seq, from_outside) in [(1, false), (2, true)] {
            let page = serde_json::json!({
                "call_id": "c1", "status": "completed", "output": "A page.", "exit_code": null,
                "duration_ms": 5, "bytes_left_out": 0, "outside_text": from_outside,
            });
            state.take_event(line(seq, "00:00.000", "tool_call_finished", page));
            assert_eq!(state.has_outside_text(), from_outside);
        }
    }

    #[test]
    fn the_last_answer_about_the_web_search_is_the_records() {
        let mut state = opened_again(vec![session_started()]);
        assert_eq!(state.search_choice(), None);
        for (seq, word, choice) in [
            (1, "off", Decision::Refused),
            (2, "read", Decision::Allowed),
        ] {
            let switched = serde_json::json!({ "tools": { "web_search": word } });
            state.take_event(line(seq, "00:00.000", "session_changed", switched));
            assert_eq!(state.search_choice(), Some(choice));
        }
    }

    #[test]
    fn the_words_on_the_tools_are_those_given_since_the_session_was_opened() {
        let given = |tools: Value| serde_json::json!({ "tools": tools });
        let changed = line(
            1,
            "00:00.000",
            "session_changed",
            given(serde_json::json!({"docs__search": "ask", "github__get_issue": "ask"})),
        );
        let mut state = opened_again(vec![session_started(), changed.clone()]);
        assert!(state.words_given().is_empty());
        state.take_event(changed);

        let told = state.give_words([("github__get_issue".to_owned(), ToolWord::Read)].into());

        let words: Vec<_> = state.words_given().into_iter().collect();
        let expected = [
            ("docs__search".to_owned(), ToolWord::Ask),
            ("github__get_issue".to_owned(), ToolWord::Read),
        ];
        assert_eq!(words, expected);
        assert_eq!(
            told,
            Action::Change(SessionChange {
                tools: [("github__get_issue".to_owned(), ToolWord::Read)].into(),
                ..SessionChange::default()
            })
        );
    }

    #[test]
    fn a_question_puts_the_files_of_the_message_away_until_it_is_answered() {
        let mut state = working();
        typed(&mut state, "see @a.txt and @");
        assert_eq!(state.due(), Some(Action::ReadFile("a.txt".to_owned())));
        let text = NamedFile {
            name: "a.txt".to_owned(),
            leads_to: None,
            read: Err(NotPicked::AnotherKind(FileKind::Text)),
        };
        state.file_read("a.txt", Answer::File(Box::new(text)));
        assert_eq!(state.named_files().len(), 1);
        assert_eq!(state.due(), Some(Action::ListFiles(None)));
        assert!(state.file_list().is_some());

        stop_a_command(&mut state);

        assert_eq!(state.file_list(), None);
        assert_eq!(state.named_files(), Vec::<&NamedFile>::new());
    }

    #[test]
    fn a_call_that_is_given_up_says_what_helps() {
        let words = |failure| failed_call_words(5, &failure, None, None);
        let refused = words(ModelFailure::AuthFailed);
        assert!(
            refused.ends_with("/model takes another key or picks another model."),
            "{refused}"
        );
        let busy = words(ModelFailure::Overloaded);
        assert!(busy.ends_with("/model picks another model."), "{busy}");
        let retried = failed_call_words(1, &ModelFailure::Overloaded, Some(1000), None);
        assert!(!retried.contains("/model"), "{retried}");
        let in_shell = failed_call_words(5, &ModelFailure::AuthFailed, None, Some("MADE_UP"));
        let says = "The key comes from MADE_UP. Change it there and start Halter again, or pick \
                    another model with /model.";
        assert!(in_shell.ends_with(says), "{in_shell}");
    }
}
