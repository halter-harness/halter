//! The settings and variables a command gives Git, which can have Git start a program.

use std::collections::{BTreeMap, BTreeSet};

use crate::destructive_list::GIT;
use crate::nested_git::settings::setting_starts_no_program;
use crate::repository_write::CLONE;
use crate::tool_arguments::{
    BOTH_READINGS, ValueOptions, abbreviates, first_positional, option_values, readings,
};
use crate::wrapper_command::Word;

/// What Git may start because of one setting or variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StartedByGit {
    /// This text, as a shell command. It ends in `"$@"` where Git adds words that nobody knows.
    Text(String),
    /// Something the command's words don't show in full.
    Hidden,
}

/// The last part of the settings whose value is a program that Git starts, such as
/// `core.sshCommand` and `diff.<name>.command`.
const PROGRAM_SETTINGS: [&str; 22] = [
    "alternaterefscommand",
    "askpass",
    "clean",
    "cmd",
    "command",
    "defaultkeycommand",
    "difffilter",
    "driver",
    "editor",
    "external",
    "fsmonitor",
    "gitproxy",
    "helper",
    "packobjectshook",
    "pager",
    "process",
    "program",
    "receivepack",
    "recentobjectshook",
    "smudge",
    "sshcommand",
    "textconv",
];

/// The ones of them that Git starts without a word of its own after them.
const SETTINGS_WITHOUT_WORDS: [&str; 7] = [
    "clean",
    "cmd",
    "defaultkeycommand",
    "difffilter",
    "pager",
    "process",
    "smudge",
];

/// The sections in which every other setting starts nothing.
const HARMLESS_SECTIONS: [&str; 16] = [
    "blame", "column", "commit", "diff", "fetch", "format", "gc", "grep", "http", "log", "pack",
    "pull", "push", "safe", "stash", "status",
];

/// The values that lead Git to no file, whatever setting or variable has them.
const NOWHERE: [&str; 2] = ["", "/dev/null"];

/// The variables whose value is a program that Git starts.
const PROGRAM_VARIABLES: [&str; 12] = [
    "EDITOR",
    "GIT_ASKPASS",
    "GIT_EDITOR",
    "GIT_EXTERNAL_DIFF",
    "GIT_PAGER",
    "GIT_PROXY_COMMAND",
    "GIT_SEQUENCE_EDITOR",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "PAGER",
    "SSH_ASKPASS",
    "VISUAL",
];

/// The variables that lead Git to a file of settings, or to a folder of programs or hooks.
const FILE_VARIABLES: [&str; 6] = [
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_EXEC_PATH",
    "GIT_TEMPLATE_DIR",
    "HOME",
    "XDG_CONFIG_HOME",
];

/// The options of `git config` that take the next word.
const CONFIG: ValueOptions = ValueOptions {
    short: "f",
    long: &["file", "blob", "type", "default", "comment", "value", "url"],
    single_dash_long: false,
};

/// The options of `git init` that take the next word.
const INIT: ValueOptions = ValueOptions {
    short: "b",
    long: &[
        "template",
        "separate-git-dir",
        "initial-branch",
        "object-format",
        "ref-format",
    ],
    single_dash_long: false,
};

/// What gives the settings of one section to another.
const RENAME_SECTION: &str = "rename-section";

/// How many variables that Git reads one command may set. The cost of reading them grows with
/// their number times the number of git calls, and a real command sets a few.
const MOST_VARIABLES: usize = 64;

/// What git may start because of the settings in its `arguments`.
///
/// They are the ones before its verb, those of `git clone` after it, and one that `git config`
/// writes for a later git. A folder whose hooks `git clone` or `git init` copies counts as one too.
///
/// What the settings of a repository itself start is not looked at, whether the command goes there with
/// `cd` or names it with `--git-dir` or `GIT_DIR`.
pub(crate) fn started_by_arguments(arguments: &[Word]) -> Vec<StartedByGit> {
    let mut started = Vec::new();
    for unknown in BOTH_READINGS {
        let verb = first_positional(arguments, &GIT, unknown).unwrap_or(arguments.len());
        let (before, after) = arguments.split_at(verb);
        let names_programs = |word: &Word| {
            word.as_deref()
                .is_some_and(|word| word.starts_with("--exec-path="))
        };
        if before.iter().any(names_programs) {
            started.push(StartedByGit::Hidden);
        }
        let mut given = option_values(before, &GIT, &["c"]);
        match after.first().and_then(Option::as_deref) {
            Some("clone") => {
                given.extend(option_values(&after[1..], &CLONE, &["c", "config"]));
                started.extend(started_by_template(&after[1..], &CLONE));
            }
            Some("init") => started.extend(started_by_template(&after[1..], &INIT)),
            Some("config") => started.extend(started_by_config(&after[1..])),
            _ => {}
        }
        for setting in given.iter().flatten() {
            // Without a value the setting is `true`.
            let (name, value) = setting.split_once('=').unwrap_or((setting, "true"));
            started.extend(started_by(name, Some(value)));
        }
        // `--config-env=NAME=VARIABLE` takes the value from a variable.
        for setting in option_values(before, &GIT, &["config-env"])
            .iter()
            .flatten()
        {
            let (name, _) = setting.rsplit_once('=').unwrap_or((setting, ""));
            started.extend(started_by(name, None));
        }
    }
    started
}

/// What git may start because of the hooks in a folder that `arguments` name as a template.
fn started_by_template(arguments: &[Word], options: &ValueOptions) -> Option<StartedByGit> {
    let folders = option_values(arguments, options, &["template"]);
    let leads_somewhere = |folder: &Word| !folder.as_deref().is_some_and(is_nowhere);
    folders
        .iter()
        .any(leads_somewhere)
        .then_some(StartedByGit::Hidden)
}

/// Whether Git reads the variable `name` in a way that can have it start a program.
pub(crate) fn is_read_by_git(name: &str) -> bool {
    name.starts_with("GIT_") || PROGRAM_VARIABLES.contains(&name) || FILE_VARIABLES.contains(&name)
}

/// What git may start because of the `variables` that are set for it. One that is set more than once
/// counts with each of its values, since a git between two of them gets the earlier one.
pub(crate) fn started_by_variables(variables: &[(String, Word)]) -> Vec<StartedByGit> {
    if variables.len() > MOST_VARIABLES {
        return vec![StartedByGit::Hidden];
    }
    let mut found = Vec::new();
    let mut keys = BTreeSet::new();
    let mut values: BTreeMap<&str, Vec<Option<&str>>> = BTreeMap::new();
    for (name, value) in variables {
        let (name, value) = (name.as_str(), value.as_deref());
        if PROGRAM_VARIABLES.contains(&name) {
            let adds_no_word = name.ends_with("PAGER");
            found.push(if adds_no_word {
                started(value)
            } else {
                started_with_more_words(value)
            });
        } else if let Some(number) = name.strip_prefix("GIT_CONFIG_KEY_") {
            keys.insert((number, value));
        } else if let Some(number) = name.strip_prefix("GIT_CONFIG_VALUE_") {
            values.entry(number).or_default().push(value);
        } else if name == "GIT_CONFIG_PARAMETERS"
            || (FILE_VARIABLES.contains(&name) && !value.is_some_and(is_nowhere))
            || (name == "GIT_ALLOW_PROTOCOL" && value.is_none_or(allows_commands))
        {
            found.push(StartedByGit::Hidden);
        }
    }
    for (number, setting) in keys {
        let Some(setting) = setting else {
            found.push(StartedByGit::Hidden);
            continue;
        };
        let set = values.get(number).map_or(&[None][..], Vec::as_slice);
        found.extend(set.iter().flat_map(|&value| started_by(setting, value)));
    }
    found
}

/// Whether the list of `protocols` has the one whose addresses are commands, as in `ext::make`.
fn allows_commands(protocols: &str) -> bool {
    protocols.split(':').any(|protocol| protocol == "ext")
}

/// What a `git config` with these `arguments` has a later git start: a setting's name and its
/// value, or a section that gets another name.
fn started_by_config(arguments: &[Word]) -> Vec<StartedByGit> {
    // Git takes the start of an option's name for the whole of it.
    let renames = |word: &str| {
        word == RENAME_SECTION
            || word
                .strip_prefix("--")
                .is_some_and(|name| abbreviates(name, RENAME_SECTION))
    };
    if arguments.iter().flatten().any(|word| renames(word)) {
        return vec![StartedByGit::Hidden];
    }
    let mut found = Vec::new();
    for words in readings(arguments, &CONFIG) {
        // `git config set core.pager less` has a word of its own before the setting.
        let is_name = |word: &Word| word.as_deref().is_some_and(|word| word.contains('.'));
        let pair = words.windows(2).find(|pair| is_name(&pair[0]));
        if let Some([Some(name), value]) = pair {
            found.extend(started_by(name, value.as_deref()));
        }
    }
    found
}

/// What the setting `name` has Git start.
///
/// An alias is hidden even when its text is there, since the words after it become part of what it
/// runs. So is any setting that is not known to start nothing.
fn started_by(name: &str, value: Option<&str>) -> Vec<StartedByGit> {
    let small = name.to_ascii_lowercase();
    let section = small.split('.').next().unwrap_or_default();
    let key = small.rsplit('.').next().unwrap_or_default();
    if section == "alias" {
        let git_words = value.filter(|value| !value.starts_with('!'));
        let text = git_words.map_or_else(
            || started(value),
            |words| StartedByGit::Text(format!("git {words}")),
        );
        return vec![StartedByGit::Hidden, text];
    }
    // A trailer's command gets the value of the trailer.
    let gets_no_words = SETTINGS_WITHOUT_WORDS.contains(&key) && section != "trailer";
    if section == "pager" || gets_no_words {
        return vec![started(value)];
    }
    if section == "credential" && key == "helper" {
        // Git asks it with this word. It adds no other before a helper has answered.
        return vec![match started(value) {
            StartedByGit::Text(text) => StartedByGit::Text(format!("{text} get")),
            StartedByGit::Hidden => StartedByGit::Hidden,
        }];
    }
    if PROGRAM_SETTINGS.contains(&key) {
        return vec![started_with_more_words(value)];
    }
    let is_harmless = HARMLESS_SECTIONS.contains(&section)
        || small == "core.whitespace"
        || (small == "core.hookspath" && value.is_some_and(is_nowhere))
        || setting_starts_no_program(name, value.unwrap_or_default());
    if is_harmless {
        Vec::new()
    } else {
        vec![StartedByGit::Hidden]
    }
}

fn is_nowhere(value: &str) -> bool {
    NOWHERE.contains(&value)
}

/// A `value` that Git gives to a shell. Some settings mark such a value with a `!`.
fn started(value: Option<&str>) -> StartedByGit {
    value.map_or(StartedByGit::Hidden, |value| {
        StartedByGit::Text(value.trim_start_matches('!').to_owned())
    })
}

/// A `value` that Git gives to a shell with words of its own after it, such as a host or a file.
fn started_with_more_words(value: Option<&str>) -> StartedByGit {
    match started(value) {
        StartedByGit::Text(text) if !text.trim().is_empty() => {
            StartedByGit::Text(format!("{text} \"$@\""))
        }
        other => other,
    }
}
