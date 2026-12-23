//! The settings page's switch for the web search.

use std::collections::BTreeMap;

use halter_core::policy::{Policy, PolicyChange};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool_word::ToolWord;
use halter_core::web_tools::{WHAT_IS_SENT, WebTool};

use super::servers::{here_and_in_new_sessions, on_or_off};
use super::{InForce, OnReturn, Row};
use crate::web_search_setup::SearchProblem;

/// The words that turn both web tools of an open session on or off, by the names of the tools.
pub(crate) fn words_for_the_search(on: bool) -> BTreeMap<String, ToolWord> {
    let word = if on { ToolWord::Read } else { ToolWord::Off };
    WebTool::ALL
        .map(|tool| (tool.name().to_owned(), word))
        .into()
}

/// The switch. Return turns the search off where the open session has it, or where new ones alone
/// do and this one never can, and on everywhere else. `problem` is what keeps new sessions from
/// it.
pub(super) fn settings_row(
    policy: &Policy,
    problem: Option<&SearchProblem>,
    in_force: &InForce,
) -> Row {
    let settings = policy.extensions.search.as_ref();
    let in_file = settings.is_some_and(|search| search.enabled);
    let here = in_force.uses_the_search();
    let has_it = in_force.has_the_search();
    let turns_on = if has_it { !here } else { !in_file };
    let blocked = problem.filter(|_| turns_on && !in_file);
    let then = if blocked.is_some() {
        OnReturn::Nothing
    } else if turns_on == in_file {
        OnReturn::SwitchSearch(turns_on)
    } else {
        OnReturn::Change(PolicyChange::Search(turns_on))
    };
    let effect = match (turns_on, has_it) {
        (true, true) => {
            "Turning it on takes effect now and costs nothing. Both tools are still in \
             the prompt."
                .to_owned()
        }
        (true, false) => new_sessions_only(in_force),
        (false, true) => "Turning it off takes effect now and costs nothing. Halter refuses every \
             call to both tools. They stay in the prompt so the cache still hits."
            .to_owned(),
        (false, false) => "This session goes on without it. Turning it off keeps it out of new \
             sessions too."
            .to_owned(),
    };
    let mut about = vec![format!(
        "Gives the model web_search and web_fetch. {WHAT_IS_SENT}"
    )];
    match (blocked, problem.filter(|_| in_file)) {
        (Some(problem), _) => about.push(cannot_be_on(problem)),
        (None, Some(problem)) => about.extend([in_new_sessions(problem), effect]),
        (None, None) => about.push(effect),
    }
    Row {
        name: "Web search".to_owned(),
        value: here_and_in_new_sessions(here, in_file, problem.is_none()).to_owned(),
        more: Vec::new(),
        about,
        does: format!("turn the web search {}", on_or_off(turns_on)),
        then,
        removes: None,
    }
}

/// Why the search can't be turned on.
fn cannot_be_on(problem: &SearchProblem) -> String {
    let (SearchProblem::Key(why) | SearchProblem::Other(why)) = problem;
    format!("It can't be turned on: {why}.")
}

/// What a problem does to new sessions while the search is on in the policy file.
fn in_new_sessions(problem: &SearchProblem) -> String {
    match problem {
        SearchProblem::Key(why) => format!("New sessions don't start with it on: {why}."),
        SearchProblem::Other(why) => format!("New sessions can't use it: {why}."),
    }
}

/// Why a search that is turned on now works in new sessions only.
fn new_sessions_only(in_force: &InForce) -> String {
    match in_force.sandbox {
        SandboxSetting::Os => "This session goes on without it. New sessions get it, such as the \
             one /new starts."
            .to_owned(),
        SandboxSetting::Outside => "This session runs without Halter's sandbox, so it has no web \
             search. Sessions with the sandbox get it."
            .to_owned(),
    }
}

/// What the page says once the policy file has the search on or off, and the open session goes by
/// `in_force`.
pub(super) fn saved_search(on: bool, in_force: &InForce) -> String {
    let now = match (on, in_force.has_the_search()) {
        (true, true) => "The web search is on in this session and in new ones.".to_owned(),
        (true, false) => format!("The web search is on. {}", new_sessions_only(in_force)),
        (false, true) => "The web search is off in this session and in new ones. Other sessions \
             that are open keep it."
            .to_owned(),
        (false, false) => "New sessions start without the web search.".to_owned(),
    };
    format!("Saved to policy.toml. {now}")
}

/// What the page says once the search is switched in the open session alone, since the policy file
/// has it that way already.
pub(crate) fn search_switched_here(on: bool) -> String {
    format!("The web search is {} in this session now.", on_or_off(on))
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use super::super::{Asked, PolicyFile, SettingsPage};
    use super::*;

    const ON: &str = "[search]\nenabled = true\n";

    /// A session that started with the search, which is on or off in it now.
    fn started_with_it(on: bool) -> InForce {
        InForce {
            tools: words_for_the_search(on),
            ..in_force()
        }
    }

    /// The page with the search's row chosen, over a policy file that holds `written`.
    fn page(written: &str, problem: Option<SearchProblem>, in_force: InForce) -> SettingsPage {
        let file = PolicyFile {
            search_problem: problem,
            ..file(written)
        };
        let mut page = SettingsPage::new(file, in_force);
        press_all(&mut page, &[KeyCode::Down, KeyCode::Down]);
        assert!(text(&page).contains("Gives the model web_search and web_fetch."));
        page
    }

    fn unset_key() -> SearchProblem {
        SearchProblem::Key("EXAMPLE_SEARCH_KEY is not set or empty".to_owned())
    }

    fn refused_host() -> SearchProblem {
        SearchProblem::Other("the policy file refuses search.example".to_owned())
    }

    #[test]
    fn return_switches_the_search_where_it_is_not_that_way_yet() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        for (written, session, value, says, wanted) in [
            (
                ON,
                started_with_it(true),
                "On",
                "refuses every call",
                Ok(false),
            ),
            (
                ON,
                started_with_it(false),
                "Off here. On in new sessions.",
                "costs nothing",
                Err(true),
            ),
            (
                ON,
                in_force(),
                "Off here. On in new sessions.",
                "keeps it out",
                Ok(false),
            ),
            (
                "",
                started_with_it(true),
                "On. Off in new sessions.",
                "costs nothing",
                Err(false),
            ),
            ("", started_with_it(false), "Off", "costs nothing", Ok(true)),
            ("", in_force(), "Off", "New sessions get it", Ok(true)),
            (
                "[search]\nenabled = false\n",
                outside,
                "Off",
                "without Halter's sandbox",
                Ok(true),
            ),
        ] {
            let mut page = page(written, None, session);

            let shown = text(&page);
            assert!(
                shown.contains(&format!("Web search    {value}\n")),
                "{shown}"
            );
            assert!(shown.contains(says), "{shown}");
            assert!(
                shown.contains("go to Parallel, which may keep them"),
                "{shown}"
            );
            // `Ok` is a change of the file, and `Err` one of the open session alone.
            let asked = match press(&mut page, KeyCode::Enter) {
                Asked::Change(_, PolicyChange::Search(on)) => Ok(on),
                Asked::SwitchSearch(on) => Err(on),
                other => panic!("{other:?}"),
            };
            assert_eq!(asked, wanted, "{shown}");
        }
    }

    #[test]
    fn a_search_that_new_sessions_could_not_use_is_not_turned_on_and_says_why() {
        for (problem, why) in [
            (
                unset_key(),
                "It can't be turned on: EXAMPLE_SEARCH_KEY is not set or empty.",
            ),
            (
                refused_host(),
                "It can't be turned on: the policy file refuses search.example.",
            ),
        ] {
            let mut page = page("", Some(problem), in_force());
            let shown = text(&page);
            assert!(shown.contains(why), "{shown}");
            assert_eq!(press(&mut page, KeyCode::Enter), Asked::Nothing);
        }
    }

    #[test]
    fn a_search_that_is_on_and_can_not_be_used_says_why_and_can_be_turned_off() {
        for (problem, session, value, why) in [
            (
                unset_key(),
                in_force(),
                "Can't be used",
                "New sessions don't start with it on:",
            ),
            (
                refused_host(),
                started_with_it(true),
                "On. New sessions can't use it.",
                "New sessions can't use it: the policy file refuses",
            ),
        ] {
            let mut page = page(ON, Some(problem), session);
            let shown = text(&page);
            assert!(
                shown.contains(&format!("Web search    {value}\n")),
                "{shown}"
            );
            assert!(shown.contains(why), "{shown}");
            let asked = press(&mut page, KeyCode::Enter);
            assert!(
                matches!(asked, Asked::Change(_, PolicyChange::Search(false))),
                "{asked:?}"
            );
        }
        // Turned off here alone, it can come back here, since this session holds the key.
        let mut page = page(ON, Some(unset_key()), started_with_it(false));
        assert_eq!(press(&mut page, KeyCode::Enter), Asked::SwitchSearch(true));
    }

    #[test]
    fn what_the_switch_came_to_is_said_for_this_session_and_new_ones() {
        for (on, session, said) in [
            (
                true,
                started_with_it(true),
                "is on in this session and in new ones.",
            ),
            (true, in_force(), "is on. This session goes on without it."),
            (
                false,
                started_with_it(false),
                "is off in this session and in new ones.",
            ),
            (
                false,
                in_force(),
                "New sessions start without the web search.",
            ),
        ] {
            let saved = saved_search(on, &session);
            assert!(saved.starts_with("Saved to policy.toml. "), "{saved}");
            assert!(saved.contains(said), "{saved}");
        }
        assert_eq!(
            search_switched_here(false),
            "The web search is off in this session now."
        );
    }
}
