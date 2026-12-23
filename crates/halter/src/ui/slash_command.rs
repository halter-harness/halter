//! The commands typed after a slash in the writing area, and the list that offers them.

use halter_core::notes::NoteText;

use crate::ui::layout::{Spacing, View};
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
    /// Shows the key list.
    Help,
    /// Shows the meter's row for every model call.
    Status,
    /// Shows the places the session can be rewound to.
    Rewind,
    /// Shows every file Halter changed in the session.
    Diff,
    /// Shows Halter's settings.
    Settings,
    /// Shows the user's notes about the project.
    Notes,
    /// Keeps this note about the project.
    Remember(NoteText),
    /// Leaves Halter.
    Quit,
}

/// One row of the list above the writing area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    /// What the row offers, as it would be typed.
    pub(crate) label: &'static str,
    /// What it does, in a few words.
    pub(crate) about: &'static str,
    /// What Enter on the row does.
    pub(crate) then: Then,
}

/// What Enter on a row of the list does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Then {
    /// Runs the command.
    Run(SlashCommand),
    /// Puts the command's name in the writing area, so its choices are listed next.
    Fill(&'static str),
}

/// The command that takes a note after it.
const REMEMBER: &str = "/remember";

/// The commands, in the order the list shows them.
static COMMANDS: [Choice; 10] = [
    Choice {
        label: "/new",
        about: "start a new session, and keep this one's record",
        then: Then::Run(SlashCommand::New),
    },
    Choice {
        label: "/resume",
        about: "open an earlier session of this project",
        then: Then::Run(SlashCommand::Resume),
    },
    Choice {
        label: "/rewind",
        about: "rewind the files and the conversation to an earlier prompt",
        then: Then::Run(SlashCommand::Rewind),
    },
    Choice {
        label: "/diff",
        about: "see every file Halter changed in this session",
        then: Then::Run(SlashCommand::Diff),
    },
    Choice {
        label: "/status",
        about: "see tokens, cache hits, cost and context for every turn",
        then: Then::Run(SlashCommand::Status),
    },
    Choice {
        label: "/settings",
        about: "change checkpoints, approvals and appearance",
        then: Then::Run(SlashCommand::Settings),
    },
    Choice {
        label: REMEMBER,
        about: "add a note about this project that new sessions get",
        then: Then::Fill("/remember "),
    },
    Choice {
        label: "/notes",
        about: "read, answer and change your notes about this project",
        then: Then::Run(SlashCommand::Notes),
    },
    Choice {
        label: "/help",
        about: "see every key",
        then: Then::Run(SlashCommand::Help),
    },
    Choice {
        label: "/quit",
        about: "leave Halter",
        then: Then::Run(SlashCommand::Quit),
    },
];

/// The commands the list shows once a letter of their names is typed. The settings page has each
/// of them too.
static TYPED_COMMANDS: [Choice; 3] = [
    Choice {
        label: "/view",
        about: "choose how much of each step to show",
        then: Then::Fill("/view "),
    },
    Choice {
        label: "/theme",
        about: "choose the colour theme",
        then: Then::Fill("/theme "),
    },
    Choice {
        label: "/spacing",
        about: "choose roomy or compact spacing",
        then: Then::Fill("/spacing "),
    },
];

/// Names that other agents have for a command, which people type out of habit, each with the name
/// it has here. The list never shows them.
const OTHER_NAMES: [(&str, &str); 3] =
    [("/clear", "/new"), ("/undo", "/rewind"), ("/exit", "/quit")];

/// The choices after `/view`.
static VIEWS: [Choice; 3] = [
    Choice {
        label: "outline",
        about: "one line for each step",
        then: Then::Run(SlashCommand::View(View::Outline)),
    },
    Choice {
        label: "folded",
        about: "each step, with long output and diffs cut short",
        then: Then::Run(SlashCommand::View(View::Folded)),
    },
    Choice {
        label: "full",
        about: "everything, as the model got it",
        then: Then::Run(SlashCommand::View(View::Full)),
    },
];

/// The choices after `/spacing`.
static SPACINGS: [Choice; 2] = [
    Choice {
        label: "roomy",
        about: "an empty row between steps",
        then: Then::Run(SlashCommand::Spacing(Spacing::Roomy)),
    },
    Choice {
        label: "compact",
        about: "no empty rows, for a small window",
        then: Then::Run(SlashCommand::Spacing(Spacing::Compact)),
    },
];

/// The choices after `/theme`.
static THEMES: [Choice; 4] = [
    Choice {
        label: "auto",
        about: "dark or light, as the terminal's background is",
        then: Then::Run(SlashCommand::Theme(ThemeName::Auto)),
    },
    Choice {
        label: "dark",
        about: "light text on dark ink",
        then: Then::Run(SlashCommand::Theme(ThemeName::Dark)),
    },
    Choice {
        label: "light",
        about: "dark text on a pale background",
        then: Then::Run(SlashCommand::Theme(ThemeName::Light)),
    },
    Choice {
        label: "terminal",
        about: "the terminal's own 16 colours, no fills",
        then: Then::Run(SlashCommand::Theme(ThemeName::Terminal)),
    },
];

/// Whether `text` is a command rather than words for the model. A space before the slash
/// sends it as words.
pub(crate) fn is_command(text: &str) -> bool {
    text.starts_with('/')
}

/// The rows the list shows for what has been typed: after a slash alone the commands of the menu,
/// then every command whose name starts with it, or once a command and a space are typed, that
/// command's choices that start with what follows. Nothing is listed past that, or for text that
/// is not a command.
pub(crate) fn choices(text: &str) -> Vec<Choice> {
    if !is_command(text) {
        return Vec::new();
    }
    // No label holds a space or a line break, so text with more of them than this matches
    // nothing.
    match text.split_once(' ') {
        None if text == "/" => COMMANDS.to_vec(),
        None => [&COMMANDS[..], &TYPED_COMMANDS]
            .into_iter()
            .flat_map(|commands| starting_with(commands, text))
            .collect(),
        Some((name, typed)) => starting_with(arguments(name), typed),
    }
}

/// The writing after Tab on `choice`, a row listed for `text`: the command's name, followed by
/// a space when it takes a choice, or the command and the whole choice.
pub(crate) fn completed(text: &str, choice: &Choice) -> String {
    match (text.split_once(' '), &choice.then) {
        (Some((name, _)), _) => format!("{name} {}", choice.label),
        (None, Then::Fill(name)) => (*name).to_owned(),
        (None, Then::Run(_)) => choice.label.to_owned(),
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
        _ => &[],
    }
}

/// Reads a whole command as typed, or says in a few words why it is not one.
pub(crate) fn parse(text: &str) -> Result<SlashCommand, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some((name, rest)) = words.split_first() else {
        return Err(format!("{text} is not a command."));
    };
    let known_as = OTHER_NAMES
        .iter()
        .find_map(|(other, name_here)| (other == name).then_some(name_here))
        .unwrap_or(name);
    let command = COMMANDS
        .iter()
        .chain(&TYPED_COMMANDS)
        .find(|command| command.label == *known_as);
    let Some(command) = command else {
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

/// What a command that takes one of its choices says when it got something else.
fn takes(name: &str) -> String {
    let labels: Vec<&str> = arguments(name).iter().map(|choice| choice.label).collect();
    match labels.split_last() {
        Some((last, [])) => format!("{name} takes {last}"),
        Some((last, others)) => format!("{name} takes {} or {last}", others.join(", ")),
        None => format!("{name} takes nothing after it."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(text: &str) -> Vec<&'static str> {
        choices(text).iter().map(|choice| choice.label).collect()
    }

    #[test]
    fn a_slash_alone_lists_the_menu() {
        assert_eq!(
            labels("/"),
            [
                "/new",
                "/resume",
                "/rewind",
                "/diff",
                "/status",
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
        assert_eq!(labels("/x"), Vec::<&str>::new());
    }

    #[test]
    fn names_from_other_agents_work_and_are_never_listed() {
        assert_eq!(parse("/clear"), Ok(SlashCommand::New));
        assert_eq!(parse("/undo"), Ok(SlashCommand::Rewind));
        assert_eq!(parse("/exit"), Ok(SlashCommand::Quit));
        assert_eq!(
            parse("/exit now"),
            Err("/exit takes nothing after it.".to_owned())
        );
        assert_eq!(labels("/c"), Vec::<&str>::new());
        assert_eq!(labels("/u"), Vec::<&str>::new());
        assert_eq!(labels("/e"), Vec::<&str>::new());
    }

    #[test]
    fn a_command_and_a_space_list_its_choices() {
        assert_eq!(labels("/view "), ["outline", "folded", "full"]);
        assert_eq!(labels("/view f"), ["folded", "full"]);
        assert_eq!(labels("/spacing c"), ["compact"]);
    }

    #[test]
    fn nothing_is_listed_for_words_or_for_a_finished_command() {
        assert_eq!(labels(" /view"), Vec::<&str>::new());
        assert_eq!(labels("fix /view"), Vec::<&str>::new());
        assert_eq!(labels("/view full more"), Vec::<&str>::new());
        assert_eq!(labels("/help "), Vec::<&str>::new());
        assert_eq!(labels("/view\nfull"), Vec::<&str>::new());
    }

    #[test]
    fn a_whole_command_is_read_with_its_choice() {
        assert_eq!(
            parse("/view outline"),
            Ok(SlashCommand::View(View::Outline))
        );
        assert_eq!(parse("/view  full "), Ok(SlashCommand::View(View::Full)));
        assert_eq!(
            parse("/spacing compact"),
            Ok(SlashCommand::Spacing(Spacing::Compact))
        );
        assert_eq!(parse("/new"), Ok(SlashCommand::New));
        assert_eq!(parse("/resume"), Ok(SlashCommand::Resume));
        assert_eq!(parse("/help"), Ok(SlashCommand::Help));
        assert_eq!(parse("/status"), Ok(SlashCommand::Status));
        assert_eq!(parse("/quit"), Ok(SlashCommand::Quit));
    }

    #[test]
    fn remember_takes_the_text_after_it_as_it_was_typed() {
        let note = |text| SlashCommand::Remember(NoteText::new(text).unwrap());
        assert_eq!(
            parse("/remember  Use tabs,  not spaces. "),
            Ok(note("Use tabs,  not spaces."))
        );
        assert_eq!(parse("/remember /view full"), Ok(note("/view full")));
        for (text, why) in [
            ("/remember ", "The note was not kept: the note is empty."),
            (
                "/remember one\ntwo",
                "The note was not kept: a note is one line, and this has more.",
            ),
        ] {
            assert_eq!(parse(text), Err(why.to_owned()));
        }
        assert_eq!(labels("/remember Use tabs."), Vec::<&str>::new());
    }

    #[test]
    fn a_wrong_command_says_why_and_how_to_send_words() {
        assert_eq!(
            parse("/usr/bin is missing"),
            Err(
                "/usr/bin is not a command. To send it as text, type a space before it.".to_owned()
            )
        );
        assert_eq!(
            parse("/view sideways"),
            Err("/view takes outline, folded or full".to_owned())
        );
        assert_eq!(
            parse("/spacing"),
            Err("/spacing takes roomy or compact".to_owned())
        );
        assert_eq!(
            parse("/quit now"),
            Err("/quit takes nothing after it.".to_owned())
        );
    }

    #[test]
    fn only_a_slash_at_the_very_start_makes_a_command() {
        assert!(is_command("/view"));
        assert!(!is_command(" /view"));
        assert!(!is_command("look at /etc/hosts"));
    }
}
