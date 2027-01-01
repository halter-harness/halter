//! Whether a command is one that the words of an ask or refuse rule name, however it writes its
//! options.

use std::collections::BTreeSet;

use crate::destructive_list::{GIT, options_of};
use crate::script_file::before_the_script;
use crate::tool_arguments::{Taken, ValueOptions, abbreviates, option_value};
use crate::wrapper_command::{Word, program_name, wrapper_options};

/// The programs that write a whole name after one dash. After any other, `-rf` is `-r` and `-f`.
const NAMES_AFTER_ONE_DASH: [&str; 14] = [
    "clang",
    "ffmpeg",
    "find",
    "g++",
    "gcc",
    "go",
    "java",
    "javac",
    "ld",
    "magick",
    "openssl",
    "terraform",
    "tofu",
    "xcodebuild",
];

/// The options of one verb of Git that have a value. A letter that no table knows is read as a flag, so
/// `-mnote` would give `-n`.
struct VerbOptions {
    verbs: &'static [&'static str],
    /// The letters that take the rest of their word, or the next word when nothing is left of it.
    take: &'static str,
    /// The letters that take the rest of their word and never the next one, as in `-uno`.
    may_hold: &'static str,
    /// The long names that take the next word.
    long: &'static [&'static str],
}

const OPTIONS_OF_GIT_VERBS: [VerbOptions; 15] = [
    VerbOptions {
        verbs: &["commit"],
        take: "CFcmt",
        may_hold: "Su",
        long: &[
            "author",
            "cleanup",
            "date",
            "file",
            "fixup",
            "message",
            "reedit-message",
            "reuse-message",
            "squash",
            "template",
            "trailer",
        ],
    },
    VerbOptions {
        verbs: &["merge", "pull"],
        take: "FXmos",
        may_hold: "Sj",
        long: &["file", "strategy", "strategy-option"],
    },
    VerbOptions {
        verbs: &["tag"],
        take: "Fmu",
        may_hold: "n",
        long: &["cleanup", "file", "local-user", "message"],
    },
    VerbOptions {
        verbs: &["checkout"],
        take: "Bb",
        may_hold: "",
        long: &["orphan"],
    },
    VerbOptions {
        verbs: &["switch"],
        take: "Cc",
        may_hold: "",
        long: &["create", "force-create", "orphan"],
    },
    VerbOptions {
        verbs: &["rebase"],
        take: "Xsx",
        may_hold: "CS",
        long: &["exec", "onto", "strategy", "strategy-option"],
    },
    VerbOptions {
        verbs: &["cherry-pick", "revert"],
        take: "Xm",
        may_hold: "S",
        long: &["mainline", "strategy", "strategy-option"],
    },
    VerbOptions {
        verbs: &["push"],
        take: "o",
        may_hold: "",
        long: &["exec", "push-option", "receive-pack", "repo"],
    },
    VerbOptions {
        verbs: &["fetch"],
        take: "jo",
        may_hold: "",
        long: &["depth", "deepen", "jobs", "server-option", "upload-pack"],
    },
    VerbOptions {
        verbs: &["clone"],
        take: "bcjou",
        may_hold: "",
        long: &[
            "branch",
            "config",
            "depth",
            "origin",
            "reference",
            "template",
            "upload-pack",
        ],
    },
    VerbOptions {
        verbs: &["branch"],
        take: "u",
        may_hold: "",
        long: &["set-upstream-to"],
    },
    VerbOptions {
        verbs: &["grep"],
        take: "ABCefm",
        may_hold: "O",
        long: &["after-context", "before-context", "context", "max-count"],
    },
    VerbOptions {
        verbs: &["diff", "log", "show"],
        take: "GLOSln",
        may_hold: "BCMUX",
        long: &["author", "format", "grep", "since", "until"],
    },
    VerbOptions {
        verbs: &["clean"],
        take: "e",
        may_hold: "",
        long: &["exclude"],
    },
    VerbOptions {
        verbs: &["stash", "worktree"],
        take: "Bbm",
        may_hold: "",
        long: &["message", "reason"],
    },
];

const NO_OPTIONS: ValueOptions = ValueOptions {
    short: "",
    long: &[],
    single_dash_long: false,
};

/// The names of Git's options that are also the start of a longer one, without the `no-` that may stand
/// before them. Git takes such a name for itself.
const WHOLE_NAMES_IN_GIT: [&str; 34] = [
    "all",
    "allow-empty",
    "color",
    "color-moved",
    "decorate",
    "decorate-refs",
    "delete",
    "dirstat",
    "edit",
    "exclude",
    "ff",
    "find-copies",
    "force",
    "get",
    "keep",
    "merge",
    "numbered",
    "output",
    "patch",
    "prune",
    "rebase",
    "recurse-submodules",
    "reference",
    "reset",
    "set-upstream",
    "signature",
    "stat",
    "strategy",
    "text",
    "unset",
    "update",
    "verify",
    "with",
    "word-diff",
];

/// Git's own options that take no value.
const FLAGS_OF_GIT: [&str; 20] = [
    "--bare",
    "--exec-path",
    "--glob-pathspecs",
    "--help",
    "--html-path",
    "--icase-pathspecs",
    "--info-path",
    "--literal-pathspecs",
    "--man-path",
    "--no-advice",
    "--no-lazy-fetch",
    "--no-optional-locks",
    "--no-pager",
    "--no-replace-objects",
    "--noglob-pathspecs",
    "--paginate",
    "--version",
    "-P",
    "-p",
    "-v",
];

/// The programs known to take the start of a long option for the whole of it.
const TAKES_SHORTENED_NAMES: [&str; 11] = [
    "chgrp", "chmod", "chown", "cp", "git", "ln", "mv", "rm", "rmdir", "shred", "truncate",
];

/// The programs that hand the words after a script's name to the script.
const RUNS_SCRIPTS: [&str; 10] = [
    "bash", "dash", "node", "perl", "php", "python", "python3", "ruby", "sh", "zsh",
];

/// Whether the call of `words` is one that `rule` names. The last `handed_on` of the words are
/// those of a command that the program starts, as `sudo` does.
///
/// - The program counts by its name, so `/usr/bin/npm publish` matches `npm publish`.
/// - An option that the rule doesn't name is skipped, as in `terraform -chdir=infra destroy`. One
///   that no table knows may or may not take the next word.
/// - An option that the rule names may stand anywhere, and letters may be joined or apart, so
///   `rm -f -r build` matches `rm -rf`. A value that the rule gives it has to be the same, and
///   one switched off with `=false` is not given. A word known to be another option's value is none.
/// - A rule that gives only an option of Git itself, such as `git -c`, is about the words before the verb.
/// - A rule that holds `--` matches only a command that starts with its very words.
/// - A word that bash builds at run time matches nothing.
pub(crate) fn matches_rule(words: &[Word], handed_on: usize, rule: &[String]) -> bool {
    let (Some((Some(program), arguments)), Some((named, wanted))) =
        (words.split_first(), rule.split_first())
    else {
        return false;
    };
    if program != named && (named.contains('/') || program_name(program) != named) {
        return false;
    }
    let is_as_written = arguments.len() >= wanted.len()
        && wanted
            .iter()
            .zip(arguments)
            .all(|(wanted, word)| word.as_ref() == Some(wanted));
    if is_as_written {
        return true;
    }
    if wanted.iter().any(|word| word == "--") {
        return false;
    }
    let program = program_name(program);
    let mut own = arguments.len().saturating_sub(handed_on);
    // The `--` before another command isn't that command's.
    let mut without_end = arguments.to_vec();
    if handed_on > 0
        && let Some(end) = without_end[..own]
            .iter()
            .position(|word| word.as_deref() == Some("--"))
    {
        without_end.remove(end);
        own -= 1;
    }
    let arguments = without_end.as_slice();
    let reader = Reader::new(program, arguments, (handed_on > 0).then_some(own));
    reader
        .readings_of_rule(wanted, &reader.table)
        .iter()
        .any(|wanted| {
            // A rule about options alone is about the program's own.
            let searched = if wanted.plain.is_empty() {
                let own = reader.before_a_script(&arguments[..own]);
                let before_the_verb = reader.others_from.filter(|_| {
                    let mut options = wanted.options.iter();
                    options.any(|option| option_value(option.word, &GIT) == Some(Taken::Next))
                });
                &own[..before_the_verb.unwrap_or(own.len()).min(own.len())]
            } else {
                arguments
            };
            reader.starts_with_plain(arguments, &wanted.plain)
                && wanted
                    .options
                    .iter()
                    .all(|option| reader.gives(searched, option))
        })
}

/// What a rule asks for after its program.
#[derive(Debug, Clone, Default)]
struct Wanted<'rule> {
    /// The words that are not options, which come first in the command and in this order.
    plain: Vec<&'rule str>,
    options: Vec<WantedOption<'rule>>,
}

#[derive(Debug, Clone)]
struct WantedOption<'rule> {
    /// The option as the rule writes it, without a value.
    word: &'rule str,
    value: Option<&'rule str>,
}

/// Reads the words of one program.
struct Reader<'call> {
    program: &'call str,
    table: ValueOptions,
    /// Where the words begin whose options are not the program's own: those of Git's verb, or of the
    /// command that a program such as `sudo` starts.
    others_from: Option<usize>,
    verb_options: Option<&'static VerbOptions>,
}

impl<'call> Reader<'call> {
    fn new(program: &'call str, arguments: &[Word], handed_on: Option<usize>) -> Reader<'call> {
        let verb = (program == "git").then(|| verb_of_git(arguments)).flatten();
        let name = verb.and_then(|at| arguments[at].as_deref());
        Reader {
            program,
            table: wrapper_options(program).unwrap_or_else(|| options_of(program)),
            others_from: verb.or(handed_on),
            verb_options: OPTIONS_OF_GIT_VERBS
                .iter()
                .find(|options| name.is_some_and(|name| options.verbs.contains(&name))),
        }
    }

    /// What the option `word` at `at` does with the word after it, or none when it is no option.
    fn taken(&self, at: usize, word: &str) -> Option<Taken> {
        if self.others_from.is_none_or(|others| at < others) {
            return option_value(word, &self.table);
        }
        if word == "-" || !word.starts_with('-') {
            return None;
        }
        if let Some(name) = word.strip_prefix("--") {
            let takes_next = self
                .verb_options
                .is_some_and(|options| options.long.contains(&name));
            return Some(match (name.contains('='), takes_next) {
                (true, _) => Taken::Inline,
                (false, true) => Taken::Next,
                (false, false) => Taken::Unknown,
            });
        }
        let (flags, value) = self.letters(at, word);
        let last = flags.chars().next_back();
        Some(match last {
            _ if !value.is_empty() => Taken::Inline,
            Some(letter) if self.takes_a_value(at, letter) == Some(Taken::Next) => Taken::Next,
            _ => Taken::Unknown,
        })
    }

    /// Whether the option `letter` in the word at `at` has a value: in the next word when its own ends with
    /// it, or only ever in its own.
    fn takes_a_value(&self, at: usize, letter: char) -> Option<Taken> {
        let (next, inline) = if self.others_from.is_none_or(|others| at < others) {
            (self.table.short, "")
        } else {
            self.verb_options
                .map_or(("", ""), |options| (options.take, options.may_hold))
        };
        if next.contains(letter) {
            Some(Taken::Next)
        } else {
            inline.contains(letter).then_some(Taken::Inline)
        }
    }

    /// The letters that the word at `at` gives, and the value that follows the last of them in it.
    fn letters<'word>(&self, at: usize, word: &'word str) -> (&'word str, &'word str) {
        let word = &word[1..];
        let end = word
            .char_indices()
            .find(|&(_, letter)| self.takes_a_value(at, letter).is_some())
            .map_or(word.len(), |(start, letter)| start + letter.len_utf8());
        word.split_at(end)
    }
    /// Each way to read a rule: a word after an option that nobody knows is its value or not.
    fn readings_of_rule<'rule>(
        &self,
        rule: &'rule [String],
        table: &ValueOptions,
    ) -> Vec<Wanted<'rule>> {
        let Some((word, rest)) = rule.split_first() else {
            return vec![Wanted::default()];
        };
        let with_plain = |mut wanted: Wanted<'rule>| {
            wanted.plain.insert(0, word);
            wanted
        };
        let Some(taken) = option_value(word, table) else {
            let others_follow = self.program == "git" || wrapper_options(self.program).is_some();
            let table = if others_follow { &NO_OPTIONS } else { table };
            let rest = self.readings_of_rule(rest, table);
            return rest.into_iter().map(with_plain).collect();
        };
        let with_option = |rest: &'rule [String], word, value| {
            let mut readings = self.readings_of_rule(rest, table);
            for wanted in &mut readings {
                wanted.options.push(WantedOption { word, value });
            }
            readings
        };
        if let Some((option, value)) = self.letter_with_value(word, table) {
            return with_option(rest, option, Some(value));
        }
        if let Some((name, value)) = word.split_once('=') {
            return with_option(rest, name, Some(value));
        }
        let next = rest.first().filter(|next| !next.starts_with('-'));
        let mut readings = Vec::new();
        if !matches!(taken, Taken::Next) || next.is_none() {
            readings = with_option(rest, word, None);
        }
        if !matches!(taken, Taken::Inline)
            && let Some(value) = next
        {
            readings.extend(with_option(&rest[1..], word, Some(value)));
        }
        readings
    }

    /// Whether the words of `arguments` that are not options can start with `plain`.
    fn starts_with_plain(&self, arguments: &[Word], plain: &[&str]) -> bool {
        // Where the reading can stand, with that many of `plain` found before it.
        let mut places = BTreeSet::from([(0, 0)]);
        while let Some((at, found)) = places.pop_first() {
            if found == plain.len() {
                return true;
            }
            let Some(Some(word)) = arguments.get(at) else {
                continue;
            };
            if word == "--" {
                let after = arguments[at + 1..].iter().map(Option::as_deref);
                let missing = plain[found..].iter().copied().map(Some);
                if after.take(missing.len()).eq(missing) {
                    return true;
                }
                continue;
            }
            let taken = self.taken(at, word);
            if taken.is_none() && word == plain[found] {
                places.insert((at + 1, found + 1));
            }
            if matches!(taken, Some(Taken::Inline | Taken::Unknown)) {
                places.insert((at + 1, found));
            }
            if matches!(taken, Some(Taken::Next | Taken::Unknown)) {
                places.insert((at + 2, found));
            }
        }
        false
    }

    /// `arguments` up to the script that the program runs, or all of them when it runs none. A word
    /// after an option may be its value, so the script is the first plain word after another.
    fn before_a_script<'words>(&self, arguments: &'words [Word]) -> &'words [Word] {
        if !RUNS_SCRIPTS.contains(&self.program) {
            return arguments;
        }
        if let Some(own) = before_the_script(self.program, arguments) {
            return own;
        }
        // A shell switches a setting off with `+e`.
        let is_option = |word: &Word| {
            word.as_deref()
                .is_some_and(|word| word.starts_with(['-', '+']))
        };
        let script = (0..arguments.len())
            .find(|&at| !is_option(&arguments[at]) && (at == 0 || !is_option(&arguments[at - 1])));
        &arguments[..script.unwrap_or(arguments.len())]
    }

    /// Whether `arguments` give the option `wanted`.
    fn gives(&self, arguments: &[Word], wanted: &WantedOption<'_>) -> bool {
        let arguments = self.before_the_end_of_options(arguments);
        if self.is_letters(wanted.word) {
            return self.gives_letters(arguments, wanted);
        }
        self.options(arguments).any(|(at, word)| {
            let (name, inline) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (word, None),
            };
            let next = || arguments.get(at + 1).and_then(Option::as_deref);
            let is_as_wanted = match wanted.value {
                None => !inline.is_some_and(|value| value.eq_ignore_ascii_case("false")),
                value => inline.or_else(next) == value,
            };
            is_as_wanted && self.is_name(name, wanted.word)
        })
    }

    /// The words of `arguments` that can be options, with where they stand. One that the option before it takes
    /// for its value is none.
    fn options<'words>(
        &self,
        arguments: &'words [Word],
    ) -> impl Iterator<Item = (usize, &'words str)> {
        let mut is_value = false;
        arguments.iter().enumerate().filter_map(move |(at, word)| {
            let word = word.as_deref();
            let is_option = !is_value && word.is_some_and(|word| word.starts_with('-'));
            is_value =
                is_option && word.is_some_and(|word| self.taken(at, word) == Some(Taken::Next));
            word.filter(|_| is_option).map(|word| (at, word))
        })
    }

    /// `arguments` up to the `--` that ends the options. One after an option that takes the next word, or may
    /// take it, is that option's value and ends nothing.
    fn before_the_end_of_options<'words>(&self, arguments: &'words [Word]) -> &'words [Word] {
        let takes_next = |at: usize| {
            let word = arguments[at].as_deref();
            let taken = word.and_then(|word| self.taken(at, word));
            matches!(taken, Some(Taken::Next | Taken::Unknown))
        };
        let end = arguments.iter().enumerate().position(|(at, word)| {
            word.as_deref() == Some("--") && !at.checked_sub(1).is_some_and(takes_next)
        });
        &arguments[..end.unwrap_or(arguments.len())]
    }

    fn is_name(&self, given: &str, wanted: &str) -> bool {
        let is_shortened = || {
            let (Some(given), Some(wanted)) = (given.strip_prefix("--"), wanted.strip_prefix("--"))
            else {
                return false;
            };
            let is_whole = self.program == "git"
                && WHOLE_NAMES_IN_GIT.contains(&given.strip_prefix("no-").unwrap_or(given));
            !is_whole && TAKES_SHORTENED_NAMES.contains(&self.program) && abbreviates(given, wanted)
        };
        // Go's programs take `--auto-approve` for `-auto-approve`.
        let is_same_name = || {
            NAMES_AFTER_ONE_DASH.contains(&self.program)
                && given.starts_with('-')
                && given.trim_start_matches('-') == wanted.trim_start_matches('-')
        };
        given == wanted || is_shortened() || is_same_name()
    }

    /// Whether the option `word` is one or more options of one letter. A number, as in `kill -19`, is one
    /// option.
    fn is_letters(&self, word: &str) -> bool {
        !word.starts_with("--")
            && word.starts_with('-')
            && !is_number(word)
            && !NAMES_AFTER_ONE_DASH.contains(&self.program)
    }

    /// The letters of `word` up to one that takes a value, and the value that follows in the same
    /// word, as in `-nprod`.
    fn letter_with_value<'word>(
        &self,
        word: &'word str,
        table: &ValueOptions,
    ) -> Option<(&'word str, &'word str)> {
        let takes_value = |letter| table.short.contains(letter);
        let at = word.find(takes_value).filter(|_| self.is_letters(word))?;
        let (option, value) = word.split_at(at + 1);
        (!value.is_empty()).then(|| (option, value.trim_start_matches('=')))
    }

    /// Whether `arguments` give each letter of `wanted`, and its value to the last one.
    fn gives_letters(&self, arguments: &[Word], wanted: &WantedOption<'_>) -> bool {
        let mut given: Vec<(char, Option<&str>)> = Vec::new();
        for (at, word) in self.options(arguments) {
            if !self.is_letters(word) {
                continue;
            }
            let next = arguments.get(at + 1).and_then(Option::as_deref);
            let (letters, _) = self.letters(at, word);
            for (index, letter) in letters.char_indices() {
                let rest = &word[1 + index + letter.len_utf8()..];
                let value = if rest.is_empty() { next } else { Some(rest) };
                given.push((letter, value.map(|value| value.trim_start_matches('='))));
            }
        }
        let last = wanted.word.chars().next_back();
        wanted.word.chars().skip(1).all(|letter| {
            let value = wanted.value.filter(|_| Some(letter) == last);
            given.iter().any(|&(given, given_value)| {
                given == letter && (value.is_none() || given_value == value)
            })
        })
    }
}

fn is_number(word: &str) -> bool {
    let digits = word.strip_prefix('-').unwrap_or_default();
    !digits.is_empty() && digits.chars().all(|digit| digit.is_ascii_digit())
}

/// Where Git's verb stands. A new option of Git's own is taken to have a value in the next word.
fn verb_of_git(arguments: &[Word]) -> Option<usize> {
    let mut at = 0;
    while let Some(Some(word)) = arguments.get(at) {
        at += match option_value(word, &GIT) {
            None => break,
            Some(Taken::Unknown) if FLAGS_OF_GIT.contains(&word.as_str()) => 1,
            Some(Taken::Inline) => 1,
            Some(Taken::Next | Taken::Unknown) => 2,
        };
    }
    (at < arguments.len()).then_some(at)
}
