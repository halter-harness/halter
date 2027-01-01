//! The commands typed after a slash in the writing area, and the list that offers them.

use std::borrow::Cow;

use halter_core::event::CheckSetting;
use halter_core::notes::NoteText;

use crate::check_words::why_refused;
use crate::skill_commands::SkillCommand;
use crate::ui::layout::{Spacing, View};
use crate::ui::settings::{Bell, OpenPages, StepTitles};
use crate::ui::theme::ThemeName;

/// A command the writing area runs instead of sending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SlashCommand {
    /// Starts a new session and closes this one.
    New,
    /// Shows the project's earlier sessions, one of which can take this one's place.
    Resume,
    /// Shows this view.
    View(View),
    /// Spaces the screen this way, whatever the window's size.
    Spacing(Spacing),
    /// Draws the screen in this theme.
    Theme(ThemeName),
    /// Lets the terminal's bell ring, or keeps it quiet.
    Bell(Bell),
    /// Has the titles of the parts of the work written this way.
    StepTitles(StepTitles),
    /// Has new pages open in the browser by themselves, or wait for the user's key.
    OpenPages(OpenPages),
    /// Shows the report on the session.
    Report,
    /// Shows the pages of the project.
    Pages,
    /// Has an inspector try the work, or shows the faults that it showed last.
    Inspect,
    /// Says what the session's check is, or none when it has none.
    ShowCheck,
    /// Makes this the session's check, or takes it away.
    SetCheck(CheckSetting),
    /// Shows the key list.
    Help,
    /// Shows the meter's row for every model call.
    Status,
    /// Shows the session's background jobs.
    Jobs,
    /// Shows the helpers that the session has asked.
    Helpers,
    /// Shows the places the session can be rewound to.
    Rewind,
    /// Compacts the older turns before the next turn, and has the model keep what this names in its
    /// notes.
    Compact(Option<String>),
    /// Shows every file Halter changed in the session.
    Diff,
    /// Shows the models the session can change to, or takes the one that this names.
    Model(Option<String>),
    /// Shows Halter's settings.
    Settings,
    /// Shows the user's notes about the project.
    Notes,
    /// Keeps this note about the project.
    Remember(NoteText),
    /// Sends these words with the skill they name.
    Skill {
        /// What the user typed, the skill's name included.
        words: String,
        /// The words with the skill's instructions, as the session gets them.
        message: String,
    },
    /// Leaves Halter.
    Quit,
}

/// One row of the list above the writing area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    /// What the row offers, as it would be typed.
    pub(crate) label: Cow<'static, str>,
    /// What it does, in a few words.
    pub(crate) about: Cow<'static, str>,
    /// What Enter on the row does.
    pub(crate) then: Then,
}

/// What Enter on a row of the list does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Then {
    /// Runs the command.
    Run(SlashCommand),
    /// Puts the command's name in the writing area, so its choices are listed next.
    Fill(Cow<'static, str>),
}

/// The command that takes a note after it.
const REMEMBER: &str = "/remember";

/// The command that takes the user's check after it.
const CHECK: &str = "/check";

/// The command that can take a model's name after it.
const MODEL: &str = "/model";

/// The command that can take what the model has to keep in its notes after it.
const COMPACT: &str = "/compact";

/// The commands, in the order the list shows them.
static COMMANDS: [Choice; 17] = [
    Choice {
        label: Cow::Borrowed("/new"),
        about: Cow::Borrowed("start a new session, and keep this one's record"),
        then: Then::Run(SlashCommand::New),
    },
    Choice {
        label: Cow::Borrowed("/resume"),
        about: Cow::Borrowed("open an earlier session of this project"),
        then: Then::Run(SlashCommand::Resume),
    },
    Choice {
        label: Cow::Borrowed("/rewind"),
        about: Cow::Borrowed("rewind the files and the conversation to an earlier prompt"),
        then: Then::Run(SlashCommand::Rewind),
    },
    Choice {
        label: Cow::Borrowed(COMPACT),
        about: Cow::Borrowed("free up context: older turns become a digest"),
        then: Then::Run(SlashCommand::Compact(None)),
    },
    Choice {
        label: Cow::Borrowed("/diff"),
        about: Cow::Borrowed("see every file Halter changed in this session"),
        then: Then::Run(SlashCommand::Diff),
    },
    Choice {
        label: Cow::Borrowed("/report"),
        about: Cow::Borrowed("see what happened in this session and what needs a look"),
        then: Then::Run(SlashCommand::Report),
    },
    Choice {
        label: Cow::Borrowed("/pages"),
        about: Cow::Borrowed("open, save, edit or delete the project's pages"),
        then: Then::Run(SlashCommand::Pages),
    },
    Choice {
        label: Cow::Borrowed("/inspect"),
        about: Cow::Borrowed("have a model try the work, and pick the faults to send"),
        then: Then::Run(SlashCommand::Inspect),
    },
    Choice {
        label: Cow::Borrowed("/status"),
        about: Cow::Borrowed("see tokens, cache hits, cost and context for every turn"),
        then: Then::Run(SlashCommand::Status),
    },
    Choice {
        label: Cow::Borrowed("/jobs"),
        about: Cow::Borrowed("see background jobs and their output, or stop one"),
        then: Then::Run(SlashCommand::Jobs),
    },
    Choice {
        label: Cow::Borrowed(MODEL),
        about: Cow::Borrowed("change the model or its reasoning effort"),
        then: Then::Run(SlashCommand::Model(None)),
    },
    Choice {
        label: Cow::Borrowed(CHECK),
        about: Cow::Borrowed("name a command that has to pass before the work is done"),
        then: Then::Fill(Cow::Borrowed("/check ")),
    },
    Choice {
        label: Cow::Borrowed("/settings"),
        about: Cow::Borrowed("change checkpoints, approvals and appearance"),
        then: Then::Run(SlashCommand::Settings),
    },
    Choice {
        label: Cow::Borrowed(REMEMBER),
        about: Cow::Borrowed("add a note about this project that new sessions get"),
        then: Then::Fill(Cow::Borrowed("/remember ")),
    },
    Choice {
        label: Cow::Borrowed("/notes"),
        about: Cow::Borrowed("read, answer and change your notes about this project"),
        then: Then::Run(SlashCommand::Notes),
    },
    Choice {
        label: Cow::Borrowed("/help"),
        about: Cow::Borrowed("see every key"),
        then: Then::Run(SlashCommand::Help),
    },
    Choice {
        label: Cow::Borrowed("/quit"),
        about: Cow::Borrowed("leave Halter"),
        then: Then::Run(SlashCommand::Quit),
    },
];

/// The commands the list shows once a letter of their names is typed. The settings page leads to each
/// of them too.
static TYPED_COMMANDS: [Choice; 6] = [
    Choice {
        label: Cow::Borrowed("/helpers"),
        about: Cow::Borrowed("see the helpers the model asked, and what each one did"),
        then: Then::Run(SlashCommand::Helpers),
    },
    Choice {
        label: Cow::Borrowed("/view"),
        about: Cow::Borrowed("choose how much of the work to show"),
        then: Then::Fill(Cow::Borrowed("/view ")),
    },
    Choice {
        label: Cow::Borrowed("/theme"),
        about: Cow::Borrowed("choose the colour theme"),
        then: Then::Fill(Cow::Borrowed("/theme ")),
    },
    Choice {
        label: Cow::Borrowed("/spacing"),
        about: Cow::Borrowed("choose roomy or compact spacing"),
        then: Then::Fill(Cow::Borrowed("/spacing ")),
    },
    Choice {
        label: Cow::Borrowed("/bell"),
        about: Cow::Borrowed("choose whether the terminal's bell rings"),
        then: Then::Fill(Cow::Borrowed("/bell ")),
    },
    Choice {
        label: Cow::Borrowed("/open-pages"),
        about: Cow::Borrowed("choose whether a new page opens in your browser by itself"),
        then: Then::Fill(Cow::Borrowed("/open-pages ")),
    },
];

/// Names that other agents have for a command, which people type out of habit, each with the name
/// it has here. The list never shows them.
const OTHER_NAMES: [(&str, &str); 3] =
    [("/clear", "/new"), ("/undo", "/rewind"), ("/exit", "/quit")];

/// The choices after `/view`.
static VIEWS: [Choice; 3] = [
    Choice {
        label: Cow::Borrowed("summary"),
        about: Cow::Borrowed("a title for each part of the work"),
        then: Then::Run(SlashCommand::View(View::Summary)),
    },
    Choice {
        label: Cow::Borrowed("steps"),
        about: Cow::Borrowed("the titles, with one row for each step"),
        then: Then::Run(SlashCommand::View(View::Steps)),
    },
    Choice {
        label: Cow::Borrowed("full"),
        about: Cow::Borrowed("everything, as the model got it"),
        then: Then::Run(SlashCommand::View(View::Full)),
    },
];

/// The choices after `/spacing`.
static SPACINGS: [Choice; 2] = [
    Choice {
        label: Cow::Borrowed("roomy"),
        about: Cow::Borrowed("an empty row between steps"),
        then: Then::Run(SlashCommand::Spacing(Spacing::Roomy)),
    },
    Choice {
        label: Cow::Borrowed("compact"),
        about: Cow::Borrowed("no empty rows, for a small window"),
        then: Then::Run(SlashCommand::Spacing(Spacing::Compact)),
    },
];

/// The choices after `/bell`.
static BELLS: [Choice; 2] = [
    Choice {
        label: Cow::Borrowed("on"),
        about: Cow::Borrowed("at a question, and when a prompt of over a minute ends"),
        then: Then::Run(SlashCommand::Bell(Bell::On)),
    },
    Choice {
        label: Cow::Borrowed("off"),
        about: Cow::Borrowed("the bell never rings"),
        then: Then::Run(SlashCommand::Bell(Bell::Off)),
    },
];

/// The choices for who writes the titles, which only the settings page offers. What the calls add was
/// measured on twenty sessions of `DeepSeek` Flash and Qwen4.
pub(crate) static STEP_TITLES: [Choice; 2] = [
    Choice {
        label: Cow::Borrowed("descriptive"),
        about: Cow::Borrowed(
            "the session's model says what each part is for, for about 5% more cost",
        ),
        then: Then::Run(SlashCommand::StepTitles(StepTitles::Descriptive)),
    },
    Choice {
        label: Cow::Borrowed("file names"),
        about: Cow::Borrowed("Halter names the files and commands, at no cost"),
        then: Then::Run(SlashCommand::StepTitles(StepTitles::FileNames)),
    },
];

/// The choices after `/open-pages`.
static OPEN_PAGES: [Choice; 2] = [
    Choice {
        label: Cow::Borrowed("on"),
        about: Cow::Borrowed("a new page opens in your browser by itself"),
        then: Then::Run(SlashCommand::OpenPages(OpenPages::On)),
    },
    Choice {
        label: Cow::Borrowed("off"),
        about: Cow::Borrowed("a new page waits for your key"),
        then: Then::Run(SlashCommand::OpenPages(OpenPages::Off)),
    },
];

/// The choices after `/theme`.
static THEMES: [Choice; 4] = [
    Choice {
        label: Cow::Borrowed("auto"),
        about: Cow::Borrowed("dark or light, as the terminal's background is"),
        then: Then::Run(SlashCommand::Theme(ThemeName::Auto)),
    },
    Choice {
        label: Cow::Borrowed("dark"),
        about: Cow::Borrowed("light text on dark ink"),
        then: Then::Run(SlashCommand::Theme(ThemeName::Dark)),
    },
    Choice {
        label: Cow::Borrowed("light"),
        about: Cow::Borrowed("dark text on a pale background"),
        then: Then::Run(SlashCommand::Theme(ThemeName::Light)),
    },
    Choice {
        label: Cow::Borrowed("terminal"),
        about: Cow::Borrowed("the terminal's own 16 colours, no fills"),
        then: Then::Run(SlashCommand::Theme(ThemeName::Terminal)),
    },
];

/// Whether `text` is a command rather than words for the model. A space before the slash
/// sends it as words.
pub(crate) fn is_command(text: &str) -> bool {
    text.starts_with('/')
}

/// Whether `label`, such as `/view`, is a command of Halter's own.
pub(crate) fn is_built_in(label: &str) -> bool {
    built_in(label).is_some()
}

/// Whether `text` calls one of `skills`, so what follows the name is a message.
pub(crate) fn calls_a_skill(text: &str, skills: &[SkillCommand]) -> bool {
    let name = text.split_whitespace().next();
    skills
        .iter()
        .any(|skill| Some(skill.label.as_str()) == name)
}

/// Halter's own command that `label` names, by its name here or by the one other agents have.
fn built_in(label: &str) -> Option<&'static Choice> {
    let known_as = OTHER_NAMES
        .iter()
        .find_map(|(other, name_here)| (*other == label).then_some(*name_here))
        .unwrap_or(label);
    COMMANDS
        .iter()
        .chain(&TYPED_COMMANDS)
        .find(|command| command.label == known_as)
}

/// The rows the list shows for what has been typed: after a slash alone the commands of the menu,
/// then every command whose name starts with it, or once a command and a space are typed, that
/// command's choices that start with what follows. The `skills` come after Halter's own commands,
/// but for one whose whole name is typed: return takes the first row, and `/q` must not quit when
/// there is a skill `q`. Nothing is listed past that, or for text that is not a command.
pub(crate) fn choices(text: &str, skills: &[SkillCommand]) -> Vec<Choice> {
    if !is_command(text) {
        return Vec::new();
    }
    // No label holds a space or a line break, so text with more of them than this matches
    // nothing.
    match text.split_once(' ') {
        // The name another agent has for a command has no row of its own, and return must not
        // take that of a skill whose name only starts with it.
        None if OTHER_NAMES.iter().any(|(other, _)| *other == text) => Vec::new(),
        None => {
            let called = skills.iter().filter(|skill| skill.label.starts_with(text));
            let (named, others): (Vec<_>, Vec<_>) = called.partition(|skill| skill.label == text);
            let mut listed: Vec<Choice> = named.into_iter().map(skill_choice).collect();
            listed.extend(starting_with(&COMMANDS, text));
            if text != "/" {
                listed.extend(starting_with(&TYPED_COMMANDS, text));
            }
            listed.extend(others.into_iter().map(skill_choice));
            listed
        }
        Some((name, typed)) => starting_with(arguments(name), typed),
    }
}

/// The row for a skill, which says that what it does is in its author's words.
fn skill_choice(skill: &SkillCommand) -> Choice {
    Choice {
        label: Cow::Owned(skill.label.clone()),
        about: Cow::Owned(format!("skill: {}", skill.description)),
        then: Then::Fill(Cow::Owned(format!("{} ", skill.label))),
    }
}

/// The writing after Tab on `choice`, a row listed for `text`: the command's name, followed by
/// a space when it takes a choice, or the command and the whole choice.
pub(crate) fn completed(text: &str, choice: &Choice) -> String {
    match (text.split_once(' '), &choice.then) {
        (Some((name, _)), _) => format!("{name} {}", choice.label),
        (None, Then::Fill(name)) => name.clone().into_owned(),
        (None, Then::Run(_)) => choice.label.clone().into_owned(),
    }
}

/// The choices that start with `typed`.
fn starting_with(choices: &[Choice], typed: &str) -> Vec<Choice> {
    choices
        .iter()
        .filter(|choice| choice.label.starts_with(typed))
        .cloned()
        .collect()
}

/// The choices a command takes after its name, or none.
fn arguments(name: &str) -> &'static [Choice] {
    match name {
        "/view" => &VIEWS,
        "/spacing" => &SPACINGS,
        "/theme" => &THEMES,
        "/bell" => &BELLS,
        "/open-pages" => &OPEN_PAGES,
        _ => &[],
    }
}

/// Reads a whole command as typed, which may call one of `skills`, or says in a few words why it
/// is not one.
pub(crate) fn parse(text: &str, skills: &[SkillCommand]) -> Result<SlashCommand, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some((name, rest)) = words.split_first() else {
        return Err(format!("{text} is not a command."));
    };
    if let Some(skill) = skills.iter().find(|skill| skill.label == *name) {
        return Ok(SlashCommand::Skill {
            words: text.to_owned(),
            message: skill.message(text),
        });
    }
    let Some(command) = built_in(name) else {
        return Err(format!(
            "{name} is not a command. To send it as text, type a space before it."
        ));
    };
    if command.label == REMEMBER {
        // Its spaces are the user's own, so what follows is not read word by word.
        let note = text.trim_start().strip_prefix(REMEMBER).unwrap_or_default();
        return NoteText::new(note)
            .map(SlashCommand::Remember)
            .map_err(|why| format!("The note was not kept: {why}."));
    }
    if command.label == CHECK {
        return check_command(text.trim_start().strip_prefix(CHECK).unwrap_or_default());
    }
    if command.label == MODEL && !rest.is_empty() {
        return Ok(SlashCommand::Model(Some(rest.join(" "))));
    }
    if command.label == COMPACT && !rest.is_empty() {
        return Ok(SlashCommand::Compact(Some(rest.join(" "))));
    }
    match (&command.then, rest) {
        (Then::Run(run), []) => Ok(run.clone()),
        (Then::Run(_), _) => Err(format!("{name} takes nothing after it.")),
        (Then::Fill(_), [argument]) => arguments(name)
            .iter()
            .find(|choice| choice.label == *argument)
            .and_then(|choice| match &choice.then {
                Then::Run(run) => Some(run.clone()),
                Then::Fill(_) => None,
            })
            .ok_or_else(|| takes(name)),
        (Then::Fill(_), _) => Err(takes(name)),
    }
}

/// What `/check` with this `rest` after it asks. The spaces in a command are the user's own.
fn check_command(rest: &str) -> Result<SlashCommand, String> {
    match rest.trim() {
        "" => Ok(SlashCommand::ShowCheck),
        "off" => Ok(SlashCommand::SetCheck(CheckSetting::Off)),
        lines if lines.contains('\n') => {
            Err("The check was not changed: it takes one line.".to_owned())
        }
        command => match why_refused(command) {
            Some(why) => Err(format!("The check was not changed: {why}.")),
            None => Ok(SlashCommand::SetCheck(CheckSetting::Command(
                command.to_owned(),
            ))),
        },
    }
}

/// What a command that takes one of its choices says when it got something else.
fn takes(name: &str) -> String {
    let labels: Vec<&str> = arguments(name)
        .iter()
        .map(|choice| choice.label.as_ref())
        .collect();
    match labels.split_last() {
        Some((last, [])) => format!("{name} takes {last}"),
        Some((last, others)) => format!("{name} takes {} or {last}", others.join(", ")),
        None => format!("{name} takes nothing after it."),
    }
}

#[cfg(test)]
mod tests {
    use halter_core::called_skill::with_skill;

    use super::*;

    fn labels(text: &str) -> Vec<String> {
        let listed = choices(text, &[]).into_iter();
        listed.map(|choice| choice.label.into_owned()).collect()
    }

    #[test]
    fn a_slash_alone_lists_the_menu() {
        assert_eq!(
            labels("/"),
            [
                "/new",
                "/resume",
                "/rewind",
                "/compact",
                "/diff",
                "/report",
                "/pages",
                "/inspect",
                "/status",
                "/jobs",
                "/model",
                "/check",
                "/settings",
                "/remember",
                "/notes",
                "/help",
                "/quit"
            ]
        );
    }

    #[test]
    fn a_letter_also_lists_the_commands_the_menu_leaves_out() {
        assert_eq!(labels("/s"), ["/status", "/settings", "/spacing"]);
        assert_eq!(labels("/v"), ["/view"]);
        assert_eq!(labels("/theme"), ["/theme"]);
        assert_eq!(labels("/x"), Vec::<String>::new());
    }

    #[test]
    fn names_from_other_agents_work_and_are_never_listed() {
        assert_eq!(parse("/clear", &[]), Ok(SlashCommand::New));
        assert_eq!(parse("/undo", &[]), Ok(SlashCommand::Rewind));
        assert_eq!(parse("/exit", &[]), Ok(SlashCommand::Quit));
        assert_eq!(
            parse("/exit now", &[]),
            Err("/exit takes nothing after it.".to_owned())
        );
        assert_eq!(labels("/c"), ["/compact", "/check"]);
        assert_eq!(labels("/cl"), Vec::<String>::new());
        assert_eq!(labels("/u"), Vec::<String>::new());
        assert_eq!(labels("/e"), Vec::<String>::new());
        assert!(["/undo", "/view", "/quit"].into_iter().all(is_built_in));
        assert!(!is_built_in("/pdf"));
    }

    #[test]
    fn a_model_can_be_named_after_its_command() {
        let model = |name: Option<&str>| Ok(SlashCommand::Model(name.map(str::to_owned)));
        assert_eq!(parse("/model", &[]), model(None));
        assert_eq!(
            parse("/model  claude   opus ", &[]),
            model(Some("claude opus"))
        );
        assert_eq!(labels("/m"), ["/model"]);
        assert_eq!(labels("/model o"), Vec::<String>::new());
    }

    #[test]
    fn a_command_and_a_space_list_its_choices() {
        assert_eq!(labels("/view "), ["summary", "steps", "full"]);
        assert_eq!(labels("/view s"), ["summary", "steps"]);
        assert_eq!(labels("/spacing c"), ["compact"]);
        assert_eq!(labels("/bell o"), ["on", "off"]);
    }

    #[test]
    fn nothing_is_listed_for_words_or_for_a_finished_command() {
        assert_eq!(labels(" /view"), Vec::<String>::new());
        assert_eq!(labels("fix /view"), Vec::<String>::new());
        assert_eq!(labels("/view full more"), Vec::<String>::new());
        assert_eq!(labels("/help "), Vec::<String>::new());
        assert_eq!(labels("/view\nfull"), Vec::<String>::new());
    }

    #[test]
    fn a_whole_command_is_read_with_its_choice() {
        assert_eq!(
            parse("/view steps", &[]),
            Ok(SlashCommand::View(View::Steps))
        );
        assert_eq!(
            parse("/view  full ", &[]),
            Ok(SlashCommand::View(View::Full))
        );
        assert_eq!(
            parse("/spacing compact", &[]),
            Ok(SlashCommand::Spacing(Spacing::Compact))
        );
        assert_eq!(parse("/new", &[]), Ok(SlashCommand::New));
        assert_eq!(parse("/resume", &[]), Ok(SlashCommand::Resume));
        assert_eq!(parse("/help", &[]), Ok(SlashCommand::Help));
        assert_eq!(parse("/status", &[]), Ok(SlashCommand::Status));
        assert_eq!(parse("/quit", &[]), Ok(SlashCommand::Quit));
    }

    #[test]
    fn what_a_compaction_has_to_keep_comes_after_its_name() {
        let compact = |keep: Option<&str>| Ok(SlashCommand::Compact(keep.map(str::to_owned)));
        assert_eq!(parse("/compact", &[]), compact(None));
        assert_eq!(
            parse("/compact keep  the parser decisions ", &[]),
            compact(Some("keep the parser decisions"))
        );
    }

    #[test]
    fn remember_takes_the_text_after_it_as_it_was_typed() {
        let note = |text| SlashCommand::Remember(NoteText::new(text).unwrap());
        assert_eq!(
            parse("/remember  Use tabs,  not spaces. ", &[]),
            Ok(note("Use tabs,  not spaces."))
        );
        assert_eq!(parse("/remember /view full", &[]), Ok(note("/view full")));
        for (text, why) in [
            ("/remember ", "The note was not kept: the note is empty."),
            (
                "/remember one\ntwo",
                "The note was not kept: a note is one line, and this has more.",
            ),
        ] {
            assert_eq!(parse(text, &[]), Err(why.to_owned()));
        }
        assert_eq!(labels("/remember Use tabs."), Vec::<String>::new());
    }

    #[test]
    fn a_check_is_named_shown_or_taken_away() {
        let set = |setting| Ok(SlashCommand::SetCheck(setting));
        let command = |text: &str| set(CheckSetting::Command(text.to_owned()));
        for (typed, asks) in [
            ("/check", Ok(SlashCommand::ShowCheck)),
            ("/check  ", Ok(SlashCommand::ShowCheck)),
            ("/check off", set(CheckSetting::Off)),
            (" /check make  test ", command("make  test")),
            ("/check off-by-one-test", command("off-by-one-test")),
            (
                "/check make\ntest",
                Err("The check was not changed: it takes one line.".to_owned()),
            ),
            ("/check pytest | tail", command("pytest | tail")),
            (
                "/check pytest | head -5",
                Err(
                    "The check was not changed: it can never fail, since `head -5` exits with 0 \
                     whatever happens. Give `pytest` instead."
                        .to_owned(),
                ),
            ),
            (
                "/check true",
                Err(
                    "The check was not changed: it can never fail, since `true` exits with 0 \
                     whatever happens. Give a command that fails when the work is wrong."
                        .to_owned(),
                ),
            ),
        ] {
            assert_eq!(parse(typed, &[]), asks, "{typed:?}");
        }
        // Return on a listed choice runs it, so the list must not offer to take the check away.
        assert_eq!(labels("/check "), Vec::<String>::new());
    }

    #[test]
    fn a_wrong_command_says_why_and_how_to_send_words() {
        assert_eq!(
            parse("/usr/bin is missing", &[]),
            Err(
                "/usr/bin is not a command. To send it as text, type a space before it.".to_owned()
            )
        );
        assert_eq!(
            parse("/view sideways", &[]),
            Err("/view takes summary, steps or full".to_owned())
        );
        assert_eq!(
            parse("/spacing", &[]),
            Err("/spacing takes roomy or compact".to_owned())
        );
        assert_eq!(
            parse("/quit now", &[]),
            Err("/quit takes nothing after it.".to_owned())
        );
    }

    #[test]
    fn only_a_slash_at_the_very_start_makes_a_command() {
        assert!(is_command("/view"));
        assert!(!is_command(" /view"));
        assert!(!is_command("look at /etc/hosts"));
    }

    fn pdf_and_plan() -> [SkillCommand; 2] {
        ["pdf", "plan"].map(|name| SkillCommand::new(name, "Fills in forms.", "Run fill.py."))
    }

    #[test]
    fn skills_are_listed_after_the_commands_in_their_authors_words() {
        let listed = choices("/", &pdf_and_plan());
        let last: Vec<&str> = listed.iter().map(|choice| choice.label.as_ref()).collect();
        assert_eq!(last[16..], ["/quit", "/pdf", "/plan"]);
        assert_eq!(listed[17].about, "skill: Fills in forms.");
        let listed = choices("/pd", &pdf_and_plan());
        assert_eq!(listed.len(), 1);
        assert_eq!(completed("/pd", &listed[0]), "/pdf ");
        assert_eq!(choices("/pdf fill", &pdf_and_plan()), []);
    }

    #[test]
    fn a_skill_whose_whole_name_is_typed_comes_before_the_commands() {
        let skills = ["q", "qr"].map(|name| SkillCommand::new(name, "Any.", "Any."));
        let first = |text: &str| choices(text, &skills)[0].label.clone();
        assert_eq!(first("/q"), "/q");
        assert_eq!(first("/qu"), "/quit");
        let labels: Vec<_> = choices("/q", &skills)
            .into_iter()
            .map(|c| c.label)
            .collect();
        assert_eq!(labels, ["/q", "/quit", "/qr"]);
    }

    #[test]
    fn a_habit_from_another_agent_is_not_taken_for_a_skill_that_starts_with_it() {
        let skills = ["exit-interview", "undo-migration"];
        let skills = skills.map(|name| SkillCommand::new(name, "Any.", "Any."));
        for (typed, runs) in [
            ("/exit", SlashCommand::Quit),
            ("/undo", SlashCommand::Rewind),
        ] {
            assert_eq!(choices(typed, &skills), []);
            assert_eq!(parse(typed, &skills), Ok(runs));
            assert_eq!(choices(&format!("{typed}-"), &skills).len(), 1);
        }
    }

    #[test]
    fn a_skill_is_called_with_all_that_follows_its_name() {
        let words = "/pdf fill in  form.pdf\nand save it";
        assert_eq!(
            parse(words, &pdf_and_plan()),
            Ok(SlashCommand::Skill {
                words: words.to_owned(),
                message: with_skill(words, "pdf", "Run fill.py."),
            })
        );
        assert!(parse("/pdfs", &pdf_and_plan()).is_err());
    }
}
