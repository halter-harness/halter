//! The settings page's list of hooks, each with its switch, and the question before a hook that can
//! block calls is turned off.

use std::path::Path;

use halter_core::extensions::HookTime;
use halter_core::policy::{HookSettings, PolicyChange};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::unseen_characters::with_unseen_written_out;

use super::servers::{here_and_in_new_sessions, on_or_off, saved_switch};
use super::{InForce, OnReturn, Question, Removal, Row, Sheet, Table, ToReview};
use crate::listed_hooks::{HookInFile, HookProblem, ListedHook, PinnedSettings, in_the_session};
use crate::listed_servers::NEW_SESSIONS_ARE_OUTSIDE;
use crate::ui::step_lines::cut;

/// The most columns a hook's name takes.
const LONGEST_NAME: usize = 30;

/// The row that opens the list.
pub(super) fn settings_row(hooks: &[ListedHook], in_force: &InForce) -> Row {
    let on = hooks.iter().filter(|hook| here(hook, in_force)).count();
    let need_review = hooks.iter().filter(|hook| {
        let waits = hook.in_file.as_ref().is_some_and(needs_review);
        waits && !here(hook, in_force)
    });
    let mut about = vec![
        "Scripts of yours that Halter runs before or after a call. One before a call can block it."
            .to_owned(),
    ];
    let then = if hooks.is_empty() {
        about.push("To set one up, add a [[hooks]] table to policy.toml.".to_owned());
        OnReturn::Nothing
    } else {
        OnReturn::Open(Sheet::Hooks)
    };
    Row {
        name: "Hooks".to_owned(),
        value: how_many(hooks.is_empty(), on, need_review.count()),
        more: Vec::new(),
        about,
        does: "open the hooks".to_owned(),
        then,
        removes: None,
    }
}

/// How many of the user's hooks or skills are `on` in the open session and how many are `waiting`
/// for a review, unless there are none.
pub(super) fn how_many(is_empty: bool, on: usize, waiting: usize) -> String {
    match (on, waiting) {
        _ if is_empty => "None".to_owned(),
        (0, 0) => "None on".to_owned(),
        (on, 0) => format!("{on} on"),
        (0, 1) => "1 needs review".to_owned(),
        (0, waiting) => format!("{waiting} need review"),
        (on, 1) => format!("{on} on, 1 needs review"),
        (on, waiting) => format!("{on} on, {waiting} need review"),
    }
}

/// The list of hooks. There is at least one.
pub(super) fn hooks_table(hooks: &[ListedHook], in_force: &InForce) -> Table {
    Table {
        headings: vec!["Hook", "Event", "Tool", "Status"],
        rows: hooks
            .iter()
            .map(|hook| switch_row(hook, in_force))
            .collect(),
    }
}

/// Whether the hook runs in the open session.
fn here(hook: &ListedHook, in_force: &InForce) -> bool {
    in_session(hook, in_force).unwrap_or(false)
}

/// Whether the open session has the hook on or off, or none when it was set up without it.
fn in_session(hook: &ListedHook, in_force: &InForce) -> Option<bool> {
    let mut hooks = in_force.hooks.iter();
    let found = hooks.find(|other| other.settings_sha256 == hook.settings_sha256)?;
    Some(found.is_on)
}

fn needs_review(in_file: &HookInFile) -> bool {
    in_file.is_on && in_file.problem == Some(HookProblem::NotApproved)
}

/// A hook with its switch. Return turns it off where the open session has it on, or where new ones
/// alone do and this one never can, and on everywhere else. One that new sessions could not run is
/// turned on in this session alone. One that the user has not approved, which this session was set
/// up without, is reviewed instead, and `x` turns it off where new ones need it.
fn switch_row(hook: &ListedHook, in_force: &InForce) -> Row {
    let name = name(&hook.command);
    let in_session = in_session(hook, in_force);
    let in_file = hook.in_file.as_ref().is_some_and(|in_file| in_file.is_on);
    let turns_on = !in_session.unwrap_or(in_file);
    let to_review = hook.in_file.as_ref().filter(|in_file| {
        in_session.is_none() && in_file.problem == Some(HookProblem::NotApproved)
    });
    let problem = match to_review {
        Some(_) => Some(what_a_review_is_for(in_file)),
        None => why_not(hook, turns_on || in_file),
    };
    let blocked = turns_on && !in_file && problem.is_some();
    let switch = Switch {
        name: name.clone(),
        pinned: hook
            .in_file
            .as_ref()
            .filter(|in_file| in_file.is_on != turns_on && !blocked)
            .map(|in_file| in_file.pinned.clone()),
        settings_sha256: hook.settings_sha256.clone(),
        turns_on,
    };
    let switches = if blocked && in_session.is_none() {
        OnReturn::Nothing
    } else if !turns_on && hook.when == HookTime::BeforeCall {
        OnReturn::Open(Sheet::Question(Question::HookOff(HookOff {
            words: what_no_guard_means(hook, in_session.is_some()),
            switch,
        })))
    } else {
        switch.to_do()
    };
    let mut about = vec![what_it_does(hook, &name, in_force)];
    about.extend(problem);
    let (then, does, removes) = match to_review {
        Some(in_file) => (
            OnReturn::Review(ToReview::Hook {
                settings: in_file.pinned.clone(),
                is_on: in_file.is_on,
            }),
            format!("review {name}"),
            in_file
                .is_on
                .then(|| Removal::Unreviewed(Box::new(switches))),
        ),
        None => (
            switches,
            format!("turn {name} {}", on_or_off(turns_on)),
            None,
        ),
    };
    if !matches!(then, OnReturn::Nothing | OnReturn::Review(_)) {
        about.push(effect(turns_on, in_session.is_some(), in_force));
    }
    Row {
        value: event(hook.when).to_owned(),
        more: vec![
            hook.tools.join(", "),
            status(hook, in_session.unwrap_or(false)).to_owned(),
        ],
        about,
        does,
        name,
        then,
        removes,
    }
}

/// The hook's program and arguments as a person would say them, with the name of each file alone.
pub(super) fn name(command: &[String]) -> String {
    let words = command.iter().map(|word| {
        let path = Path::new(word);
        let file = path.file_name().filter(|_| path.is_absolute());
        file.map_or_else(|| word.clone(), |file| file.to_string_lossy().into_owned())
    });
    let words: Vec<String> = words.collect();
    cut(&with_unseen_written_out(&words.join(" ")), LONGEST_NAME)
}

fn event(when: HookTime) -> &'static str {
    match when {
        HookTime::BeforeCall => "before_call",
        HookTime::AfterCall => "after_call",
    }
}

/// Whether the hook is on in the open session, and in new ones where that differs.
fn status(hook: &ListedHook, here: bool) -> &'static str {
    let Some(in_file) = &hook.in_file else {
        return here_and_in_new_sessions(here, false, false);
    };
    match (needs_review(in_file), here) {
        (true, true) => "On here. Needs review.",
        (true, false) => "Needs review",
        (false, _) => here_and_in_new_sessions(here, in_file.is_on, in_file.problem.is_none()),
    }
}

/// The calls to `tools`, as in "shell commands and edits".
fn calls(tools: &[String]) -> String {
    let calls = tools.iter().map(|tool| match tool.as_str() {
        "shell" => "shell commands".to_owned(),
        "edit" => "edits".to_owned(),
        "web_search" => "web searches".to_owned(),
        other => format!("calls to {other}"),
    });
    let mut calls: Vec<String> = calls.collect();
    match calls.pop() {
        Some(last) if !calls.is_empty() => format!("{} and {last}", calls.join(", ")),
        last => last.unwrap_or_default(),
    }
}

/// What the hook is for, and in which projects.
fn what_it_does(hook: &ListedHook, name: &str, in_force: &InForce) -> String {
    let calls = calls(&hook.tools);
    let does = match hook.when {
        HookTime::BeforeCall => format!("{name} can block {calls} before they run."),
        HookTime::AfterCall => format!(
            "{name} runs after {calls}. It can change files in the workspace, and the model reads \
             what it prints."
        ),
    };
    let applies = match hook
        .in_file
        .as_ref()
        .map(|in_file| in_file.folders.as_slice())
    {
        None => {
            "policy.toml doesn't have it any more, so new sessions start without it.".to_owned()
        }
        Some([]) => "It applies to all projects.".to_owned(),
        Some([folder]) if *folder == in_force.project => "It applies to this project.".to_owned(),
        Some(folders) => format!("It applies to projects in {}.", folders.join(" and ")),
    };
    format!("{does} {applies}")
}

/// Why a hook that the user has not approved, which is on or off in the policy file, waits for a
/// review.
fn what_a_review_is_for(is_on: bool) -> String {
    let until_then = if is_on {
        "so no new session starts in this project"
    } else {
        "so it can't be on"
    };
    format!(
        "You have not approved it with these settings, {until_then}. A review shows you all of it \
         first."
    )
}

/// What a yes to the hook with these `settings`, which the user was just shown, means.
pub(super) fn approve_words(settings: &HookSettings) -> String {
    let calls = calls(&settings.tools);
    let does = match settings.when {
        HookTime::BeforeCall => format!(
            "Halter will run it before {calls}, without asking you. It can read the workspace and \
             block a call."
        ),
        HookTime::AfterCall => format!(
            "Halter will run it after {calls}, without asking you. It can read and change files \
             in the workspace, and the model reads what it prints."
        ),
    };
    format!(
        "{does} It runs in a sandbox with no network and no credentials. Your yes covers these \
         settings and files as they were shown. When one of them changes, no new session starts \
         until you approve it again."
    )
}

/// What the page says of new sessions once a hook that the policy file has on is approved.
pub(crate) const NEW_ONES_RUN_IT: &str = "New sessions run it, such as the one /new starts.";

/// What the page says when the hook with these `settings` can't be shown for the reason `why`.
pub(super) fn hook_not_shown(settings: &PinnedSettings, why: &str) -> String {
    let why = with_unseen_written_out(why);
    format!("{} can't be shown: {why}.", name(&command_of(settings)))
}

/// Why new sessions can't run the hook, where the user has them run it or is about to.
fn why_not(hook: &ListedHook, is_wanted: bool) -> Option<String> {
    let in_file = hook.in_file.as_ref();
    let problem = in_file.and_then(|in_file| in_file.problem.as_ref());
    if !is_wanted {
        return None;
    }
    let Some(in_file) = in_file else {
        return Some("It can be on in this session alone.".to_owned());
    };
    Some(match (problem?, in_file.is_on) {
        (HookProblem::NotApproved, true) => {
            "You have not approved it with these settings, so no session starts in this project. \
             Approve it with `halter hooks`, or turn it off."
                .to_owned()
        }
        (HookProblem::NotApproved, false) => {
            "You have not approved it with these settings. Set `enabled = true` in its table in \
             policy.toml, and then approve it with `halter hooks`."
                .to_owned()
        }
        (HookProblem::ApprovalsUnread(why), _) => format!("New sessions can't run it: {why}."),
        (HookProblem::Outside, _) => {
            format!("New sessions can't run it: {NEW_SESSIONS_ARE_OUTSIDE}.")
        }
    })
}

/// What the switch does in the open session, which has the hook or was set up without it.
fn effect(turns_on: bool, has_it: bool, in_force: &InForce) -> String {
    match (turns_on, has_it) {
        (_, true) => format!(
            "Turning it {} counts from the next call and costs nothing.",
            on_or_off(turns_on)
        ),
        (true, false) => new_sessions_only(in_force),
        (false, false) => {
            "This session goes on without it. Turning it off keeps it out of new sessions too."
                .to_owned()
        }
    }
}

/// Why a hook that is turned on now runs in new sessions only.
fn new_sessions_only(in_force: &InForce) -> String {
    match in_force.sandbox {
        SandboxSetting::Os => {
            "This session started without it. New sessions run it, such as the one /new starts."
        }
        SandboxSetting::Outside => {
            "This session runs without Halter's sandbox, so it runs no hook. Sessions with the \
             sandbox run it."
        }
    }
    .to_owned()
}

/// What it means to have a hook before calls off.
fn what_no_guard_means(hook: &ListedHook, has_it: bool) -> String {
    let calls = calls(&hook.tools);
    let folders = hook
        .in_file
        .as_ref()
        .map(|in_file| in_file.folders.as_slice());
    let turned_off_there = hook.in_file.as_ref().is_some_and(|in_file| in_file.is_on);
    let new_ones = match folders {
        _ if !turned_off_there => None,
        None => None,
        Some([]) => Some("new sessions of all projects".to_owned()),
        Some(folders) => Some(format!("new sessions in {}", folders.join(" and "))),
    };
    let here = has_it.then(|| "this session, starting with the next call".to_owned());
    let places: Vec<String> = here.into_iter().chain(new_ones).collect();
    format!(
        "This before_call hook can block {calls}. With it off, what it would have blocked can run \
         in {}.",
        places.join(", and in ")
    )
}

/// The switch of a hook, to one side.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Switch {
    name: String,
    /// What names the hook in the policy file, or none when only the open session is to change.
    pinned: Option<PinnedSettings>,
    settings_sha256: String,
    turns_on: bool,
}

impl Switch {
    fn to_do(&self) -> OnReturn {
        let on = self.turns_on;
        match &self.pinned {
            Some(hook) => OnReturn::Change(PolicyChange::Hook {
                hook: hook.clone(),
                on,
            }),
            None => OnReturn::SwitchHook(self.settings_sha256.clone(), on),
        }
    }
}

/// The question before a hook that can block calls is turned off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HookOff {
    words: String,
    switch: Switch,
}

impl HookOff {
    pub(super) fn title(&self) -> String {
        format!("Turn off {}?", self.switch.name)
    }

    pub(super) fn words(&self) -> String {
        self.words.clone()
    }

    pub(super) fn to_do(&self) -> OnReturn {
        self.switch.to_do()
    }
}

/// The program and arguments among these settings of a hook.
fn command_of(settings: &PinnedSettings) -> Vec<String> {
    let command = settings
        .get("command")
        .and_then(|command| command.as_array());
    let words = command
        .into_iter()
        .flatten()
        .filter_map(|word| word.as_str());
    words.map(str::to_owned).collect()
}

/// What the page says once the policy file has the hook with these settings on or off, and the open
/// session goes by `in_force`.
pub(super) fn saved_hook(hook: &PinnedSettings, on: bool, in_force: &InForce) -> String {
    let words = command_of(hook);
    let has_it = in_the_session(&in_force.hooks, hook).is_some();
    let only_new = || format!("{} is on. {}", name(&words), new_sessions_only(in_force));
    saved_switch(&name(&words), on, has_it, only_new)
}

/// What the page says of a hook with this `command` that could not be turned on, since it could not
/// start for the reason `why`.
pub(crate) fn hook_stays_off(command: &[String], why: &str) -> String {
    format!(
        "{} stays off: {}. To look at it again, set `enabled = true` in its table in policy.toml \
         and run `halter hooks`.",
        name(command),
        with_unseen_written_out(why)
    )
}

/// What the page says once a hook with this `command` is switched in the open session alone.
pub(crate) fn hook_switched_here(command: &[String], on: bool) -> String {
    super::switched_here(&name(command), on)
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::extensions::SetHook;
    use halter_core::pins::Pin;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{LOOK, file, in_force, press, press_all, text};
    use super::super::{Asked, PolicyFile, Reviewed, SettingsPage};
    use super::*;
    use crate::hooks::ReadHook;
    use crate::listed_hooks::SessionHook;
    use crate::session_hooks::pinned_key;
    use crate::ui::key_hints::KeyHint;
    use crate::ui::key_names::MAC;

    const RETURN: KeyCode = KeyCode::Enter;

    /// A made-up hook that is set up for every project and approved, on or off in the policy file.
    pub(crate) fn hook(name: &str, when: HookTime, tools: &[&str], is_on: bool) -> ListedHook {
        let command = vec![format!("/home/dev/hooks/{name}")];
        let pinned: PinnedSettings = [("command".to_owned(), serde_json::json!(command))].into();
        ListedHook {
            settings_sha256: pinned_key(&pinned),
            when,
            tools: tools.iter().map(|&tool| tool.to_owned()).collect(),
            command,
            in_file: Some(HookInFile {
                pinned,
                folders: Vec::new(),
                is_on,
                problem: None,
            }),
        }
    }

    /// What a session goes by that has each of `hooks` the way the policy file has it.
    pub(crate) fn session_with(hooks: &[ListedHook]) -> InForce {
        let hooks = hooks.iter().map(|hook| SessionHook {
            settings_sha256: hook.settings_sha256.clone(),
            set: SetHook {
                when: hook.when,
                tools: hook.tools.clone(),
                command: hook.command.clone(),
                pin_sha256: "77aa".to_owned(),
            },
            is_on: hook.in_file.as_ref().is_some_and(|in_file| in_file.is_on),
        });
        InForce {
            hooks: hooks.collect(),
            ..in_force()
        }
    }

    fn guard(is_on: bool) -> ListedHook {
        hook("guard.sh", HookTime::BeforeCall, &["shell"], is_on)
    }

    /// The same hook with what else the policy file says of it.
    fn with(hook: ListedHook, change: impl FnOnce(&mut HookInFile)) -> ListedHook {
        let mut in_file = hook.in_file.clone();
        in_file.as_mut().map(change);
        ListedHook { in_file, ..hook }
    }

    /// The page on its list of hooks, with the first one chosen.
    fn page(hooks: Vec<ListedHook>, in_force: InForce) -> SettingsPage {
        let mut page = SettingsPage::new(PolicyFile { hooks, ..file("") }, in_force);
        press_all(&mut page, &[KeyCode::Down, KeyCode::Down, RETURN]);
        page
    }

    fn in_one_row(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// What Return came to, the yes to a question included.
    #[derive(Debug, PartialEq)]
    enum Switched {
        InTheFile(bool),
        HereAlone(bool),
        IsReviewed,
        Nothing,
    }
    use Switched::{HereAlone, InTheFile, IsReviewed, Nothing};

    /// What the page says of a switch that the open session follows.
    const NEXT_CALL: &str = "counts from the next call and costs nothing";

    /// Checks the row of `hook` in this session, and what Return on it comes to.
    fn assert_row(
        (hook, session, status, says, switched): (ListedHook, InForce, &str, &str, Switched),
    ) {
        let mut page = page(vec![hook], session);
        let shown = in_one_row(&text(&page));
        let row = format!("guard.sh before_call shell {status} guard.sh can block shell");
        assert!(shown.contains(&row), "{shown}");
        assert!(shown.contains(says), "{shown}");
        let mut asked = press(&mut page, RETURN);
        let asks_first = text(&page).contains("Turn off guard.sh?");
        assert_eq!(
            asks_first,
            matches!(switched, InTheFile(false) | HereAlone(false)),
            "{shown}"
        );
        if asks_first {
            assert_eq!(asked, Asked::Nothing);
            assert_eq!(press(&mut page, RETURN), Asked::Nothing);
            asked = press(&mut page, KeyCode::Char('y'));
        }
        let switched_now = match asked {
            Asked::Change(_, PolicyChange::Hook { on, .. }) => InTheFile(on),
            Asked::SwitchHook(_, on) => HereAlone(on),
            Asked::Review(ToReview::Hook { settings, .. }) => {
                assert_eq!(Some(settings), guard(true).in_file.map(|hook| hook.pinned));
                IsReviewed
            }
            Asked::Nothing => Nothing,
            other => panic!("{other:?}"),
        };
        assert_eq!(switched_now, switched, "{shown}");
    }

    #[test]
    fn return_switches_a_hook_where_it_is_not_that_way_yet() {
        let here = |is_on| session_with(&[guard(is_on)]);
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        for row in [
            (guard(true), here(true), "On", NEXT_CALL, InTheFile(false)),
            (guard(false), here(false), "Off", NEXT_CALL, InTheFile(true)),
            (
                guard(true),
                here(false),
                "Off here. On in new sessions.",
                NEXT_CALL,
                HereAlone(true),
            ),
            (
                guard(false),
                here(true),
                "On. Off in new sessions.",
                NEXT_CALL,
                HereAlone(false),
            ),
            (
                guard(true),
                in_force(),
                "Off here. On in new sessions.",
                "keeps it out of new sessions too",
                InTheFile(false),
            ),
            (
                guard(false),
                in_force(),
                "Off",
                "such as the one /new starts",
                InTheFile(true),
            ),
            (
                guard(false),
                outside,
                "Off",
                "so it runs no hook",
                InTheFile(true),
            ),
        ] {
            assert_row(row);
        }
    }

    #[test]
    fn a_hook_that_new_sessions_can_not_run_is_only_switched_where_that_helps() {
        let here = |is_on| session_with(&[guard(is_on)]);
        let problem = |is_on, problem: HookProblem| {
            with(guard(is_on), |in_file| in_file.problem = Some(problem))
        };
        let unread = || HookProblem::ApprovalsUnread("pins.json is damaged".to_owned());
        let gone = || ListedHook {
            in_file: None,
            ..guard(false)
        };
        for row in [
            (
                problem(true, HookProblem::NotApproved),
                in_force(),
                "Needs review",
                "so no new session starts in this project. A review shows you all of it first.",
                IsReviewed,
            ),
            (
                problem(true, HookProblem::NotApproved),
                here(true),
                "On here. Needs review.",
                "so no session starts in this project",
                InTheFile(false),
            ),
            (
                problem(false, HookProblem::NotApproved),
                in_force(),
                "Off",
                "so it can't be on. A review shows you all of it first.",
                IsReviewed,
            ),
            (
                problem(false, HookProblem::NotApproved),
                here(false),
                "Off",
                NEXT_CALL,
                HereAlone(true),
            ),
            (
                problem(true, unread()),
                in_force(),
                "Can't be used",
                "New sessions can't run it: pins.json is damaged.",
                InTheFile(false),
            ),
            (
                problem(false, HookProblem::Outside),
                in_force(),
                "Off",
                "New sessions can't run it: sandbox is \"outside\"",
                Nothing,
            ),
            (
                gone(),
                here(true),
                "On. Off in new sessions.",
                "policy.toml doesn't have it any more",
                HereAlone(false),
            ),
            (
                gone(),
                here(false),
                "Off",
                "It can be on in this session alone.",
                HereAlone(true),
            ),
        ] {
            assert_row(row);
        }
    }

    #[test]
    fn a_hook_that_keeps_new_sessions_from_starting_can_be_turned_off_unreviewed() {
        let x = KeyCode::Char('x');
        let waits = |hook| with(hook, |it| it.problem = Some(HookProblem::NotApproved));
        let format = |is_on| hook("format.sh", HookTime::AfterCall, &["edit"], is_on);
        let keys = |page: &SettingsPage| {
            let keys = page.keys(&MAC, LOOK);
            format!("{keys:?}")
        };

        let mut guarded = page(vec![waits(guard(true))], in_force());
        assert!(
            keys(&guarded).contains("turn guard.sh off"),
            "{}",
            keys(&guarded)
        );
        assert_eq!(press(&mut guarded, x), Asked::Nothing);
        let asked = in_one_row(&text(&guarded));
        assert!(
            asked.contains("can run in new sessions of all projects."),
            "{asked}"
        );
        assert!(matches!(
            press(&mut guarded, KeyCode::Char('y')),
            Asked::Change(_, PolicyChange::Hook { on: false, .. })
        ));

        let mut formats = page(vec![waits(format(true))], in_force());
        assert!(matches!(
            press(&mut formats, x),
            Asked::Change(_, PolicyChange::Hook { on: false, .. })
        ));
        for other in [waits(format(false)), format(true)] {
            let mut page = page(vec![other], in_force());
            assert!(!keys(&page).contains("\"x\""), "{}", keys(&page));
            assert_eq!(press(&mut page, x), Asked::Nothing);
        }
    }

    #[test]
    fn the_question_after_a_review_says_what_the_hook_can_do_and_turns_on_one_that_is_off() {
        let settings = |when, enabled| HookSettings {
            when,
            enabled,
            ..crate::hooks::tests::hook("/home/dev/hooks/guard.sh")
        };
        for (settings, does, yes) in [
            (
                settings(HookTime::BeforeCall, true),
                "run it before shell commands, without asking you. It can read the workspace and \
                 block a call.",
                "approve it",
            ),
            (
                settings(HookTime::AfterCall, false),
                "run it after shell commands, without asking you. It can read and change files",
                "approve it and turn it on",
            ),
        ] {
            let read = Reviewed::Hook {
                is_on: settings.enabled,
                hook: Box::new(ReadHook {
                    settings,
                    pin: Pin::default(),
                }),
            };
            let mut page = page(vec![guard(true)], in_force());
            page.ask_about(read.clone());
            let shown = in_one_row(&text(&page));
            assert!(
                shown.starts_with("Approve guard.sh? Halter will"),
                "{shown}"
            );
            assert!(shown.contains(does), "{shown}");
            let keys = page.keys(&MAC, LOOK);
            assert_eq!(keys, [KeyHint::new("y", yes)]);
            assert_eq!(page.escape(), "leave it as it is");
            assert_eq!(press(&mut page, KeyCode::Char('y')), Asked::Approve(read));
        }
    }

    #[test]
    fn a_hook_after_calls_is_turned_off_without_a_question() {
        let format = hook("format.sh", HookTime::AfterCall, &["edit"], true);
        let mut page = page(vec![format.clone()], session_with(&[format]));
        let shown = in_one_row(&text(&page));
        assert!(
            shown.contains("format.sh runs after edits. It can change files"),
            "{shown}"
        );
        assert!(matches!(
            press(&mut page, RETURN),
            Asked::Change(_, PolicyChange::Hook { on: false, .. })
        ));
    }

    #[test]
    fn the_question_says_what_can_run_without_the_guard_and_where() {
        let mine = |is_on| {
            let calls = &["shell", "edit", "web_search", "github__create_issue"];
            let guard = hook("guard.sh", HookTime::BeforeCall, calls, is_on);
            with(guard, |in_file| {
                in_file.folders = vec!["~/code".to_owned(), "~/code/dates".to_owned()];
            })
        };
        for (hook, session, says) in [
            (
                guard(true),
                session_with(&[guard(true)]),
                "can block shell commands. With it off, what it would have blocked can run in \
                 this session, starting with the next call, and in new sessions of all projects.",
            ),
            (
                guard(false),
                session_with(&[guard(true)]),
                "can run in this session, starting with the next call.",
            ),
            (
                mine(true),
                in_force(),
                "can block shell commands, edits, web searches and calls to github__create_issue. \
                 With it off, what it would have blocked can run in new sessions in ~/code and \
                 ~/code/dates.",
            ),
        ] {
            let mut page = page(vec![hook], session);
            press(&mut page, RETURN);
            assert_eq!(page.escape(), "keep it on");
            let shown = in_one_row(&text(&page));
            assert!(shown.ends_with(says), "{shown}");
        }
    }

    #[test]
    fn a_hook_says_which_projects_it_applies_to() {
        for (folders, says) in [
            (&[][..], "It applies to all projects."),
            (&["~/code/dates"], "It applies to this project."),
            (&["~/code"], "It applies to projects in ~/code."),
        ] {
            let folders: Vec<String> = folders.iter().map(|&folder| folder.to_owned()).collect();
            let hook = with(guard(true), |in_file| in_file.folders = folders);
            let shown = in_one_row(&text(&page(vec![hook], in_force())));
            assert!(shown.contains(says), "{shown}");
        }
    }

    #[test]
    fn the_first_page_counts_the_hooks_that_are_on_and_those_that_need_a_review() {
        let other = |name: &str| {
            let hook = hook(name, HookTime::AfterCall, &["edit"], true);
            with(hook, |in_file| {
                in_file.problem = Some(HookProblem::NotApproved);
            })
        };
        let on = || session_with(&[guard(true)]);
        let (one, two) = (|| other("one.sh"), || other("two.sh"));
        for (hooks, session, value) in [
            (vec![], in_force(), "None"),
            (vec![guard(false)], in_force(), "None on"),
            (vec![guard(true)], on(), "1 on"),
            (vec![guard(true), one()], on(), "1 on, 1 needs review"),
            (vec![guard(true), one(), two()], on(), "1 on, 2 need review"),
            (vec![one()], in_force(), "1 needs review"),
            (vec![one(), two()], in_force(), "2 need review"),
            (vec![one()], session_with(&[one()]), "1 on"),
        ] {
            assert_eq!(settings_row(&hooks, &session).value, value);
        }
    }

    #[test]
    fn two_hooks_of_one_name_keep_the_row_that_is_chosen_after_a_change() {
        let edits = with(
            hook("check.sh", HookTime::AfterCall, &["edit"], true),
            |_| (),
        );
        let shells = hook("check.sh", HookTime::AfterCall, &["shell"], true);
        let hooks = vec![edits, shells];
        let mut page = page(hooks.clone(), in_force());
        press(&mut page, KeyCode::Down);
        let file = PolicyFile { hooks, ..file("") };
        page.file_is(file, in_force(), None, super::super::tests::LOOK);
        assert!(text(&page).contains("check.sh runs after shell commands."));
    }

    #[test]
    fn hooks_that_have_left_the_file_and_the_session_close_their_sheet() {
        let mut page = page(vec![guard(true)], in_force());
        assert!(!text(&page).contains("Appearance"));
        page.file_is(file(""), in_force(), None, super::super::tests::LOOK);
        assert!(text(&page).contains("Appearance"));
    }

    #[test]
    fn d_shows_a_script_on_the_hooks_own_sheet_alone() {
        let hooks: Vec<ListedHook> = (0..8).map(|_| guard(true)).collect();
        let mut page = page(hooks, in_force());
        let command = guard(true).command;
        let show = KeyCode::Char('d');
        assert_eq!(press(&mut page, show), Asked::ShowScript(command));
        press(&mut page, KeyCode::Esc);
        assert_eq!(press(&mut page, show), Asked::Nothing);
    }

    #[test]
    fn a_hook_is_named_by_its_files_and_a_long_or_hidden_name_is_made_plain() {
        for (command, expected) in [
            (&["/home/dev/hooks/guard.sh"][..], "guard.sh"),
            (
                &["/usr/bin/python3", "/home/dev/hooks/guard.py", "--strict"],
                "python3 guard.py --strict",
            ),
            (&["/home/dev/hooks/a\u{202e}b.sh"], "a\\u{202e}b.sh"),
            (
                &["/bin/sh", "a/path/that/is/not/whole/and/goes/on.sh"],
                "sh a/path/that/is/not/whole/a…",
            ),
        ] {
            let command: Vec<String> = command.iter().map(|&word| word.to_owned()).collect();
            assert_eq!(name(&command), expected);
        }
    }

    #[test]
    fn what_a_switch_came_to_is_said_for_this_session_and_new_ones() {
        let pinned = guard(true).in_file.unwrap().pinned;
        let has_it = session_with(&[guard(true)]);
        for (on, session, said) in [
            (true, &has_it, "guard.sh is on in this session and in new"),
            (true, &in_force(), "guard.sh is on. This session started"),
            (false, &has_it, "guard.sh is off in this session and in new"),
            (false, &in_force(), "New sessions start without guard.sh."),
        ] {
            let saved = saved_hook(&pinned, on, session);
            assert!(saved.starts_with(&format!("Saved to policy.toml. {said}")));
        }
        let command = guard(true).command;
        assert_eq!(
            hook_switched_here(&command, false),
            "guard.sh is off in this session now."
        );
    }
}
