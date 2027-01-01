//! Reads which files a command shows and what it searches for.

use std::path::Path;

use crate::command_result::only_shows;
use crate::command_walk::{Call, walk_command};
use crate::reading_only::only_reads;
use crate::tool_arguments::{UnknownOption, ValueOptions, option_values, positionals};
use crate::workspace_loss::without_dots;
use crate::wrapper_command::{Word, program_name};

/// What a command that only shows something looks at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LookedAt {
    /// The files that it shows, as it names them, each once.
    pub files: Vec<String>,
    /// What it searches files for, each once.
    pub searches: Vec<String>,
    /// Whether it looks outside the project.
    pub(crate) is_elsewhere: bool,
    /// Whether it may do more than read, as with a script or an option that can start a program, or steps
    /// into another folder, which its names then start from.
    pub(crate) may_do_more: bool,
}

/// What people write to drop output or to join errors to it. None of it writes a file.
const WRITES_NO_FILE: [&str; 5] = [
    "&>/dev/null",
    "2>/dev/null",
    "2> /dev/null",
    ">/dev/null",
    "2>&1",
];

/// The options of `head` and `tail` that take the next word.
const ENDS: ValueOptions = ValueOptions {
    short: "nc",
    long: &["lines", "bytes"],
    single_dash_long: false,
};

/// The options of `sed` that take the next word.
const SED: ValueOptions = ValueOptions {
    short: "ef",
    long: &["expression", "file"],
    single_dash_long: false,
};

/// The options of `grep` that take the next word.
const GREP: ValueOptions = ValueOptions {
    short: "ABCDdefm",
    long: &[
        "after-context",
        "before-context",
        "binary-files",
        "context",
        "devices",
        "directories",
        "exclude",
        "exclude-dir",
        "exclude-from",
        "file",
        "group-separator",
        "include",
        "label",
        "max-count",
        "regexp",
    ],
    single_dash_long: false,
};

/// The options of `rg` that take the next word.
const RG: ValueOptions = ValueOptions {
    short: "ABCEMTdefgjmrt",
    long: &[
        "after-context",
        "before-context",
        "color",
        "colors",
        "context",
        "context-separator",
        "dfa-size-limit",
        "encoding",
        "engine",
        "field-context-separator",
        "field-match-separator",
        "file",
        "generate",
        "glob",
        "hostname-bin",
        "hyperlink-format",
        "iglob",
        "ignore-file",
        "max-columns",
        "max-count",
        "max-depth",
        "max-filesize",
        "path-separator",
        "pre",
        "pre-glob",
        "regex-size-limit",
        "regexp",
        "replace",
        "sort",
        "sortr",
        "threads",
        "type",
        "type-add",
        "type-clear",
        "type-not",
    ],
    single_dash_long: false,
};

/// No option takes the next word.
const NONE: ValueOptions = ValueOptions {
    short: "",
    long: &[],
    single_dash_long: false,
};

/// What `command`, which runs in the folder `workspace`, looks at, or none when it can do anything else
/// than show something. One that only lists folders or shows the history looks at nothing that is named
/// here.
pub(crate) fn looked_at(command: &str, workspace: &str) -> Option<LookedAt> {
    let walk = walk_command(command);
    let shows = |call: &Call| only_shows(call) && !starts(call, "tee");
    if walk.calls.is_empty() || may_write_a_file(command) || !walk.calls.iter().all(shows) {
        return None;
    }
    let mut looked_at = LookedAt {
        may_do_more: !only_reads(&walk),
        ..LookedAt::default()
    };
    for call in &walk.calls {
        let (files, searches) = named(&call.words);
        looked_at.is_elsewhere |= names_a_place_outside(call, &files, &searches, workspace);
        add(&mut looked_at.files, files);
        add(&mut looked_at.searches, searches);
    }
    Some(looked_at)
}

fn starts(call: &Call, program: &str) -> bool {
    let first = call.words.first().and_then(Option::as_deref);
    first.map(program_name) == Some(program)
}

/// Whether a word of `call` leads out of `workspace`. What it searches for is no place, nor is a script
/// for `sed`, which can begin with a slash too.
fn names_a_place_outside(
    call: &Call,
    files: &[String],
    searches: &[String],
    workspace: &str,
) -> bool {
    let leads_out = |word: &String| {
        let path = without_dots(&Path::new(workspace).join(word));
        word.starts_with('~') || !path.starts_with(workspace)
    };
    if starts(call, "sed") {
        return files.iter().any(leads_out);
    }
    let mut words = call.words.iter().skip(1).flatten();
    words.any(|word| !searches.contains(word) && leads_out(word))
}

/// Whether `command` has a `>` that can lead to a file. One in quotes counts too.
fn may_write_a_file(command: &str) -> bool {
    let mut rest = command.to_owned();
    for harmless in WRITES_NO_FILE {
        rest = rest.replace(harmless, " ");
    }
    rest.contains('>')
}

fn add(to: &mut Vec<String>, found: Vec<String>) {
    for name in found {
        if !to.contains(&name) {
            to.push(name);
        }
    }
}

/// The files that the program of `words` shows, and what it searches for.
fn named(words: &[Word]) -> (Vec<String>, Vec<String>) {
    let Some((Some(program), rest)) = words.split_first() else {
        return (Vec::new(), Vec::new());
    };
    let others = |options| positionals(rest, options, UnknownOption::Flag);
    match program_name(program) {
        "cat" | "less" | "nl" | "tac" => (files(others(&NONE)), Vec::new()),
        "head" | "tail" => (files(others(&ENDS)), Vec::new()),
        "sed" => {
            let has_script =
                !option_values(rest, &SED, &["e", "expression", "f", "file"]).is_empty();
            let mut others = others(&SED);
            if !has_script && !others.is_empty() {
                others.remove(0);
            }
            (files(others), Vec::new())
        }
        "egrep" | "fgrep" | "grep" => (Vec::new(), searches(rest, &GREP)),
        "rg" => (Vec::new(), searches(rest, &RG)),
        _ => (Vec::new(), Vec::new()),
    }
}

/// Those of `words` that can name a file.
fn files(words: Vec<Word>) -> Vec<String> {
    let is_name = |word: &String| word.chars().any(char::is_alphabetic);
    words.into_iter().flatten().filter(is_name).collect()
}

/// What a search with the words `rest` after its program looks for. One that only lists files or takes its
/// patterns from a file names nothing.
fn searches(rest: &[Word], options: &ValueOptions) -> Vec<String> {
    let given = option_values(rest, options, &["e", "regexp"]);
    let only_lists = ["--files", "--type-list"];
    let lists = |word: &Word| {
        word.as_deref()
            .is_some_and(|word| only_lists.contains(&word))
    };
    let has_file = !option_values(rest, options, &["f", "file"]).is_empty();
    let patterns = if rest.iter().any(lists) || (given.is_empty() && has_file) {
        Vec::new()
    } else if given.is_empty() {
        let first = positionals(rest, options, UnknownOption::Flag).into_iter();
        first.take(1).collect()
    } else {
        given
    };
    let has_words = |pattern: &String| !pattern.trim().is_empty();
    patterns.into_iter().flatten().filter(has_words).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_that_only_shows_something_names_its_files_and_searches() {
        for (command, files, searches) in [
            (
                "cat src/a.py src/b.py",
                vec!["src/a.py", "src/b.py"],
                vec![],
            ),
            ("cat a.py; cat a.py", vec!["a.py"], vec![]),
            ("sed -n '1,80p' src/a.py", vec!["src/a.py"], vec![]),
            ("sed -n -e 1,80p -e '$p' a.py", vec!["a.py"], vec![]),
            ("nl -ba a.py | sed -n '5,9p'", vec!["a.py"], vec![]),
            (
                "head -n 20 a.py && tail -c 9 b.py",
                vec!["a.py", "b.py"],
                vec![],
            ),
            ("tail -20 a.py 2>/dev/null", vec!["a.py"], vec![]),
            ("rg -n -A 3 'leap year' src", vec![], vec!["leap year"]),
            ("rg -tpy -g '!x' leap", vec![], vec!["leap"]),
            ("rg --color never leap src", vec![], vec!["leap"]),
            ("rg --files src", vec![], vec![]),
            ("rg --type-list", vec![], vec![]),
            ("grep -f words.txt notes.txt", vec![], vec![]),
            ("grep -f words.txt -e day a.txt", vec![], vec!["day"]),
            (
                "grep -rn --include '*.py' -e day -e month .",
                vec![],
                vec!["day", "month"],
            ),
            ("cat a.py | grep -c day 2>&1", vec!["a.py"], vec!["day"]),
            ("ls -la && git log --oneline | head -5", vec![], vec![]),
            ("for f in *.py; do cat \"$f\"; done", vec![], vec![]),
        ] {
            let found = looked_at(command, "/work/dates").unwrap_or_else(|| panic!("{command}"));
            assert_eq!(found.files, files, "{command}");
            assert_eq!(found.searches, searches, "{command}");
        }
    }

    #[test]
    fn a_command_that_can_do_more_is_not_one_that_looks() {
        for command in [
            "",
            "pytest -q",
            "cat a.py && make",
            "cat a.py > b.py",
            "cat a.py | tee b.py",
            "sed -i s/a/b/ a.py",
            "echo done >> log.txt 2>&1",
        ] {
            assert_eq!(looked_at(command, "/work/dates"), None, "{command}");
        }
    }
}
