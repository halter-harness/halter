//! The settings page's switch for the web search.

use std::collections::BTreeMap;

use halter_core::policy::{Policy, PolicyChange};
use halter_core::tool_word::ToolWord;
use halter_core::web_tools::{WHAT_IS_SENT, WebTool};
use halter_core::when_asked::WhenAsked;

use super::joining::{ON_FROM_THE_NEXT_PROMPT, from_the_next_prompt, switched_at_the_next_prompt};
use super::servers::{here_and_in_new_sessions, on_or_off};
use super::{InForce, OnReturn, Question, Row, Sheet, new_sessions_ask};
use crate::additions::Addition;
use crate::web_search_setup::{ONLY_LOCAL_MODELS, SearchProblem};

/// The words that turn both web tools of an open session on or off, by the names of the tools.
pub(crate) fn words_for_the_search(on: bool) -> BTreeMap<String, ToolWord> {
    let word = if on { ToolWord::Read } else { ToolWord::Off };
    WebTool::ALL
        .map(|tool| (tool.name().to_owned(), word))
        .into()
}

/// Whether the search is on in a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
    On,
    Off,
    /// Nobody has said yet, so Halter asks before the first search.
    AsksFirst,
}

/// The search in the open session, as the word on it says.
fn here(in_force: &InForce) -> Search {
    match in_force.tools.get(WebTool::Search.name()) {
        Some(ToolWord::Read | ToolWord::Free) => Search::On,
        Some(ToolWord::Ask) => Search::AsksFirst,
        Some(ToolWord::Off) | None => Search::Off,
    }
}

/// The search in new terminal sessions, where `problem` keeps them from it or nothing does.
fn in_new_sessions(policy: &Policy, problem: Option<&SearchProblem>) -> Search {
    let a_person_answers = match new_sessions_ask(policy) {
        WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Review => true,
        WhenAsked::Refuse | WhenAsked::Allow | WhenAsked::Bypass => false,
    };
    match &policy.extensions.search {
        Some(settings) if settings.enabled => Search::On,
        None if a_person_answers && problem.is_none() => Search::AsksFirst,
        Some(_) | None => Search::Off,
    }
}

/// The search in the open session, and in new ones where that differs. It `is_usable` in those or
/// not.
fn status(here: Search, new: Search, is_usable: bool) -> &'static str {
    match (here, new) {
        (Search::AsksFirst, Search::AsksFirst) => "Asks first",
        (Search::AsksFirst, Search::On) if is_usable => "Asks first here. On in new sessions.",
        (Search::AsksFirst, Search::On) => "Asks first. New sessions can't use it.",
        (Search::AsksFirst, Search::Off) => "Asks first here. Off in new sessions.",
        (Search::On, Search::AsksFirst) => "On here. New sessions ask first.",
        (Search::Off, Search::AsksFirst) => "Off here. New sessions ask first.",
        (Search::On | Search::Off, Search::On | Search::Off) => {
            here_and_in_new_sessions(here == Search::On, new == Search::On, is_usable)
        }
    }
}

/// The switch. Return turns the search off where the open session has it on or is getting it, or
/// where new ones alone do and this one never can, and on everywhere else. `problem` is what keeps new sessions
/// from it, so with one it is turned on in this session alone.
pub(super) fn settings_row(
    policy: &Policy,
    problem: Option<&SearchProblem>,
    in_force: &InForce,
) -> Row {
    if in_force.only_local.is_on() {
        return Row {
            name: "Web search".to_owned(),
            value: "Off".to_owned(),
            more: Vec::new(),
            about: vec![format!(
                "Gives the model web_search and web_fetch. It can't be turned on: \
                 {ONLY_LOCAL_MODELS}."
            )],
            does: "turn the web search on".to_owned(),
            then: OnReturn::Nothing,
            removes: None,
        };
    }
    let (here, new) = (here(in_force), in_new_sessions(policy, problem));
    let has_it = in_force.has_the_search();
    let is_getting_it = in_force.is_getting(&Addition::WebSearch);
    let can_get_it = in_force.can_be_given_tools() && problem.is_none();
    let turns_on = match (has_it, can_get_it) {
        (true, _) => here != Search::On,
        (false, true) => !is_getting_it,
        (false, false) => new != Search::On,
    };
    let not_for_new_ones = problem.filter(|_| turns_on && new != Search::On);
    let blocked = not_for_new_ones.filter(|_| !has_it);
    let settings = policy.extensions.search.as_ref();
    let then = if blocked.is_some() {
        OnReturn::Nothing
    } else {
        let the_file_has_it_so = settings.is_some_and(|settings| settings.enabled == turns_on);
        match (turns_on, the_file_has_it_so || not_for_new_ones.is_some()) {
            (true, true) => OnReturn::Open(Sheet::Question(Question::SearchOnHere)),
            (true, false) => OnReturn::Open(Sheet::Question(Question::SearchOn)),
            (false, true) => OnReturn::SwitchSearch(false),
            (false, false) => OnReturn::Change(PolicyChange::Search(false)),
        }
    };
    let mut about = vec![format!(
        "Gives the model web_search and web_fetch. {WHAT_IS_SENT}"
    )];
    match (blocked, problem.filter(|_| new == Search::On || turns_on)) {
        (Some(problem), _) => about.push(cannot_be_on(problem)),
        (None, Some(problem)) => {
            about.extend([
                left_out_of_new_sessions(problem),
                effect(turns_on, here, in_force),
            ]);
        }
        (None, None) => about.push(effect(turns_on, here, in_force)),
    }
    Row {
        name: "Web search".to_owned(),
        value: if is_getting_it {
            ON_FROM_THE_NEXT_PROMPT
        } else {
            status(here, new, problem.is_none())
        }
        .to_owned(),
        more: Vec::new(),
        about,
        does: format!("turn the web search {}", on_or_off(turns_on)),
        then,
        removes: None,
    }
}

/// What the switch does in the open session, and what it costs.
fn effect(turns_on: bool, here: Search, in_force: &InForce) -> String {
    let effect = match (turns_on, in_force.has_the_search()) {
        (true, true) if here == Search::AsksFirst => {
            "Halter asks you before the first search, and your answer turns it on or off. Turning \
             it on now costs nothing, since both tools are in the prompt already."
        }
        (true, true) => {
            "Turning it on takes effect now and costs nothing. Both tools are still in the prompt."
        }
        (true, false) if in_force.can_be_given_tools() => {
            let is_in_the_prompt = in_force.told_of.contains(WebTool::Search.name());
            return from_the_next_prompt(is_in_the_prompt, in_force);
        }
        (true, false) => WITHOUT_THE_SANDBOX,
        (false, true) => {
            "Turning it off takes effect now and costs nothing. Halter refuses every call to both \
             tools. They stay in the prompt so the cache still hits."
        }
        (false, false) => "This session goes on without it, and new sessions start without it.",
    };
    effect.to_owned()
}

/// What a yes to turning the search on makes possible.
pub(super) fn what_turning_it_on_means(in_force: &InForce) -> String {
    let where_it_counts = if in_force.has_the_search() || in_force.can_be_given_tools() {
        "in this session and new ones"
    } else {
        "in new sessions"
    };
    format!("The model can then search the web {where_it_counts}. {WHAT_IS_SENT}")
}

/// What a yes to turning the search on makes possible where new sessions have it already.
pub(super) fn what_turning_it_on_here_means() -> String {
    format!("The model can then search the web in this session. {WHAT_IS_SENT}")
}

/// Why the search can't be turned on.
fn cannot_be_on(problem: &SearchProblem) -> String {
    let (SearchProblem::Key(why) | SearchProblem::Other(why)) = problem;
    format!("It can't be turned on: {why}.")
}

/// What a problem does to new sessions while the search is on in the policy file.
fn left_out_of_new_sessions(problem: &SearchProblem) -> String {
    match problem {
        SearchProblem::Key(why) => format!("New sessions don't start with it on: {why}."),
        SearchProblem::Other(why) => format!("New sessions can't use it: {why}."),
    }
}

/// Why a session without Halter's sandbox has no search.
const WITHOUT_THE_SANDBOX: &str = "This session runs without Halter's sandbox, so it has no web \
    search. Sessions with the sandbox get it.";

/// What the page says once the policy file has the search on or off, and the open session goes by
/// `in_force`.
pub(super) fn saved_search(on: bool, in_force: &InForce) -> String {
    let now = match (on, in_force.has_the_search()) {
        (true, true) => "The web search is on in this session and in new ones.".to_owned(),
        (true, false) if in_force.can_be_given_tools() => "The web search is on in new sessions, \
             and in this one from the next prompt on."
            .to_owned(),
        (true, false) => format!("The web search is on. {WITHOUT_THE_SANDBOX}"),
        (false, true) => "The web search is off in this session and in new ones. Other sessions \
             that are open keep it."
            .to_owned(),
        (false, false) => "New sessions start without the web search.".to_owned(),
    };
    format!("Saved to policy.toml. {now}")
}

/// What the page says once the search is switched in the open session alone, since the policy file
/// has it that way already.
pub(crate) fn search_switched_here(on: bool, in_force: &InForce) -> String {
    if in_force.has_the_search() {
        format!("The web search is {} in this session now.", on_or_off(on))
    } else {
        switched_at_the_next_prompt("The web search", on)
    }
}

#[cfg(test)]
mod tests {
    use halter_core::approval::Decision;
    use halter_core::sandbox_setting::SandboxSetting;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use super::super::{Asked, PolicyFile, SettingsPage};
    use super::*;

    const ON: &str = "[search]\nenabled = true\n";
    const OFF: &str = "[search]\nenabled = false\n";

    /// A session that started with the search, which is on or off in it now.
    fn started_with_it(on: bool) -> InForce {
        InForce {
            tools: words_for_the_search(on),
            ..in_force()
        }
    }

    /// A session that gets it with its next prompt.
    fn about_to() -> InForce {
        InForce {
            joining: [Addition::WebSearch].into(),
            ..in_force()
        }
    }

    /// A session that started before the user said whether the search is on.
    fn asks() -> InForce {
        let ask = WebTool::ALL.map(|tool| (tool.name().to_owned(), ToolWord::Ask));
        InForce {
            tools: ask.into(),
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
        press_all(&mut page, &[KeyCode::Down; 4]);
        assert!(text(&page).contains("Gives the model web_search and web_fetch."));
        page
    }

    /// The page's words, wherever its rows break.
    fn in_one_row(shown: &str) -> String {
        shown.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// What the search's row says beside its name.
    fn now(shown: &str) -> &str {
        let row = shown
            .lines()
            .find_map(|line| line.split_once("Web search "));
        row.unwrap().1.trim()
    }

    fn unset_key() -> SearchProblem {
        SearchProblem::Key("EXAMPLE_SEARCH_KEY is not set or empty".to_owned())
    }

    fn refused_host() -> SearchProblem {
        SearchProblem::Other("the policy file refuses search.example".to_owned())
    }

    /// What Return changed: the policy file, or the open session alone.
    #[derive(Debug, PartialEq)]
    enum Switched {
        InTheFile(bool),
        HereAlone(bool),
        Nothing,
    }

    fn turns_it_on(asked: &Asked) -> bool {
        matches!(
            asked,
            Asked::Change(_, PolicyChange::Search(true)) | Asked::SwitchSearch(true)
        )
    }

    fn press_return(page: &mut SettingsPage) -> Switched {
        let mut asked = press(page, KeyCode::Enter);
        if text(page).contains("Turn the web search on?") {
            assert_eq!(asked, Asked::Nothing);
            assert!(in_one_row(&text(page)).contains("go to Parallel, which may keep them"));
            assert_eq!(press(page, KeyCode::Enter), Asked::Nothing);
            asked = press(page, KeyCode::Char('y'));
            assert!(turns_it_on(&asked), "{asked:?}");
        } else {
            assert!(!turns_it_on(&asked), "{asked:?}");
        }
        match asked {
            Asked::Change(_, PolicyChange::Search(on)) => Switched::InTheFile(on),
            Asked::SwitchSearch(on) => Switched::HereAlone(on),
            Asked::Nothing => Switched::Nothing,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_session_without_the_sandbox_is_not_given_the_search() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        let mut page = page(OFF, None, outside);

        let shown = text(&page);
        assert_eq!(now(&shown), "Off");
        assert!(
            in_one_row(&shown).contains("without Halter's sandbox"),
            "{shown}"
        );
        assert_eq!(press_return(&mut page), Switched::InTheFile(true));
    }

    #[test]
    fn return_switches_the_search_where_it_is_not_that_way_yet() {
        use Switched::{HereAlone, InTheFile};

        let (on, off) = (|| started_with_it(true), || started_with_it(false));
        for (written, session, value, says, switched) in [
            (ON, on(), "On", "refuses every call", InTheFile(false)),
            (
                ON,
                off(),
                "Off here. On in new sessions.",
                "still in the prompt",
                HereAlone(true),
            ),
            (
                ON,
                asks(),
                "Asks first here. On in new sessions.",
                "before the first",
                HereAlone(true),
            ),
            (
                ON,
                in_force(),
                "Off here. On in new sessions.",
                "gets it from the next prompt on",
                HereAlone(true),
            ),
            (
                ON,
                about_to(),
                "On from the next prompt",
                "new sessions start without it",
                InTheFile(false),
            ),
            (
                OFF,
                about_to(),
                "On from the next prompt",
                "This session goes on without it",
                HereAlone(false),
            ),
            (
                OFF,
                on(),
                "On. Off in new sessions.",
                "refuses every call",
                HereAlone(false),
            ),
            (OFF, off(), "Off", "still in the prompt", InTheFile(true)),
            (
                OFF,
                asks(),
                "Asks first here. Off in new sessions.",
                "before the first",
                InTheFile(true),
            ),
            (
                "",
                on(),
                "On here. New sessions ask first.",
                "refuses every call",
                InTheFile(false),
            ),
            (
                "",
                off(),
                "Off here. New sessions ask first.",
                "still in the prompt",
                InTheFile(true),
            ),
            (
                "",
                asks(),
                "Asks first",
                "before the first search",
                InTheFile(true),
            ),
            (
                "",
                in_force(),
                "Off here. New sessions ask first.",
                "gets it from the next prompt on",
                InTheFile(true),
            ),
        ] {
            let mut page = page(written, None, session);

            let shown = text(&page);
            assert_eq!(now(&shown), value);
            let words = in_one_row(&shown);
            assert!(words.contains(says), "{shown}");
            assert!(
                words.contains("go to Parallel, which may keep them"),
                "{shown}"
            );
            assert_eq!(press_return(&mut page), switched, "{shown}");
        }
    }

    #[test]
    fn a_new_session_asks_first_only_where_a_person_answers_and_the_search_works() {
        for (written, problem, value) in [
            ("when_asked = \"refuse\"\n", None, "Off"),
            (
                "when_asked = \"wait\"\n",
                None,
                "Off here. New sessions ask first.",
            ),
            ("", Some(refused_host()), "Off"),
        ] {
            let shown = text(&page(written, problem, in_force()));
            assert_eq!(now(&shown), value);
        }
    }

    #[test]
    fn an_answer_to_the_question_is_what_holds_where_the_session_asked_it() {
        for (answer, value) in [
            (Some(Decision::Allowed), "On here. New sessions ask first."),
            (Some(Decision::Refused), "Off here. New sessions ask first."),
            (None, "Asks first"),
        ] {
            let mut session = asks();
            session.search_was_asked_about(answer);
            let shown = text(&page("", None, session));
            assert_eq!(now(&shown), value);
        }
        // Turned on in the policy file after a no, or never set up.
        for session in [started_with_it(true), in_force()] {
            let mut asked = session.clone();
            asked.search_was_asked_about(Some(Decision::Refused));
            assert_eq!(asked, session);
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
            assert!(in_one_row(&shown).contains(why), "{shown}");
            assert_eq!(press_return(&mut page), Switched::Nothing);
        }
        // The open session has it, so it can come back there, and the file stays as it is.
        for (written, session) in [(OFF, started_with_it(false)), ("", asks())] {
            let mut page = page(written, Some(refused_host()), session);
            let shown = text(&page);
            let why = "New sessions can't use it: the policy file refuses search.example.";
            assert!(in_one_row(&shown).contains(why), "{shown}");
            assert_eq!(press_return(&mut page), Switched::HereAlone(true));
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
            assert_eq!(now(&shown), value);
            assert!(in_one_row(&shown).contains(why), "{shown}");
            let asked = press(&mut page, KeyCode::Enter);
            assert!(
                matches!(asked, Asked::Change(_, PolicyChange::Search(false))),
                "{asked:?}"
            );
        }
        // A session that asks first is not turned off by return, and new ones still can't use it.
        let asks = text(&page(ON, Some(unset_key()), asks()));
        assert_eq!(now(&asks), "Asks first. New sessions can't use it.");
        // Off is saved also where the file has said nothing, so that no later session asks.
        let mut unset = page("", Some(unset_key()), started_with_it(true));
        assert_eq!(press_return(&mut unset), Switched::InTheFile(false));
        // Turned off here alone, it can come back here, since this session holds the key.
        let mut page = page(ON, Some(unset_key()), started_with_it(false));
        assert_eq!(press_return(&mut page), Switched::HereAlone(true));
    }

    #[test]
    fn what_the_model_was_told_of_before_costs_nothing_to_turn_on_again() {
        let costly = InForce {
            uncached_once: Some("50K tokens".to_owned()),
            ..in_force()
        };
        let told_of = InForce {
            told_of: [WebTool::Search.name().to_owned()].into(),
            ..costly.clone()
        };
        for (session, costs, says) in [
            (costly, true, "without the cache: 50K tokens."),
            (
                told_of,
                false,
                "It costs nothing, since its tools are still",
            ),
        ] {
            let shown = in_one_row(&text(&page(OFF, None, session)));
            assert!(shown.contains(says), "{shown}");
            assert_eq!(shown.contains("50K tokens"), costs, "{shown}");
        }
    }

    #[test]
    fn what_the_switch_came_to_is_said_for_this_session_and_new_ones() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        for (on, session, said) in [
            (true, outside, "runs without Halter's sandbox"),
            (
                true,
                started_with_it(true),
                "is on in this session and in new ones.",
            ),
            (true, in_force(), "and in this one from the next prompt on."),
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
        for (session, on, said) in [
            (
                started_with_it(true),
                false,
                "The web search is off in this session now.",
            ),
            (
                in_force(),
                true,
                "The web search is on in this session from the next prompt on.",
            ),
            (
                in_force(),
                false,
                "The web search stays off in this session.",
            ),
        ] {
            assert_eq!(search_switched_here(on, &session), said);
        }
    }

    #[test]
    fn it_stays_off_where_only_local_models_are_allowed() {
        for session in [started_with_it(false), in_force()] {
            let mut session = session;
            session.only_local.by_project = true;
            let mut page = page(ON, None, session);
            let shown = text(&page);
            assert_eq!(now(&shown), "Off");
            assert!(
                in_one_row(&shown).contains("only local models are allowed"),
                "{shown}"
            );
            assert_eq!(press_return(&mut page), Switched::Nothing);
        }
    }
}
