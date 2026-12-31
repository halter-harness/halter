//! Whether a command is one that the words of an ask or refuse rule name, however it writes its
//! options.

use std::collections::BTreeSet;

use crate::destructive_list::options_of;
use crate::script_file::before_the_script;
use crate::tool_arguments::{Taken, ValueOptions, abbreviates, option_value};
use crate::wrapper_command::{Word, program_name};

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

/// The letters after which the rest of a word is a value, by program and verb. A letter that no
/// table knows is read as a flag, so `-mnote` would give `-n`.
const VALUE_LETTERS: [(&str, &str, &str); 3] = [
    ("git", "commit", "CFcm"),
    ("git", "merge", "FXms"),
    ("git", "tag", "Fmu"),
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
///   `rm -f -r build` matches `rm -rf`. A value that the rule gives it has to be the same.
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
    let mut reader = Reader {
        program,
        table: options_of(program),
        value_letters: "",
    };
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
    let verb = VALUE_LETTERS
        .iter()
        .find(|(of, verb, _)| *of == program && reader.starts_with_plain(arguments, &[verb]));
    if let Some((_, _, letters)) = verb {
        reader.value_letters = letters;
    }
    reader.readings_of_rule(wanted).iter().any(|wanted| {
        // A rule about options alone is about the program's own.
        let searched = if wanted.plain.is_empty() {
            reader.before_a_script(&arguments[..own])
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
    /// More letters whose value may follow in the same word.
    value_letters: &'static str,
}

impl Reader<'_> {
    /// Each way to read a rule: a word after an option that nobody knows is its value or not.
    fn readings_of_rule<'rule>(&self, rule: &'rule [String]) -> Vec<Wanted<'rule>> {
        let Some((word, rest)) = rule.split_first() else {
            return vec![Wanted::default()];
        };
        let with_plain = |mut wanted: Wanted<'rule>| {
            wanted.plain.insert(0, word);
            wanted
        };
        let Some(taken) = option_value(word, &self.table) else {
            let rest = self.readings_of_rule(rest);
            return rest.into_iter().map(with_plain).collect();
        };
        let with_option = |rest: &'rule [String], word, value| {
            let mut readings = self.readings_of_rule(rest);
            for wanted in &mut readings {
                wanted.options.push(WantedOption { word, value });
            }
            readings
        };
        if let Some((option, value)) = self.letter_with_value(word) {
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
            let taken = option_value(word, &self.table);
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
        arguments.iter().enumerate().any(|(at, word)| {
            let Some(word) = word.as_deref() else {
                return false;
            };
            let (name, inline) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (word, None),
            };
            let next = || arguments.get(at + 1).and_then(Option::as_deref);
            self.is_name(name, wanted.word)
                && (wanted.value.is_none() || inline.or_else(next) == wanted.value)
        })
    }

    /// `arguments` up to the `--` that ends the options. One after an option that takes the next word, or may
    /// take it, is that option's value and ends nothing.
    fn before_the_end_of_options<'words>(&self, arguments: &'words [Word]) -> &'words [Word] {
        let takes_next = |word: Option<&str>| {
            let Some(word) = word else {
                return false;
            };
            let holds_its_value = self.is_letters(word)
                && word
                    .find(|letter| self.value_letters.contains(letter))
                    .is_some_and(|at| at + 1 < word.len());
            let taken = option_value(word, &self.table);
            !holds_its_value && matches!(taken, Some(Taken::Next | Taken::Unknown))
        };
        let mut before = None;
        let end = arguments.iter().position(|word| {
            let word = word.as_deref();
            let ends = word == Some("--") && !takes_next(before);
            before = word;
            ends
        });
        &arguments[..end.unwrap_or(arguments.len())]
    }

    fn is_name(&self, given: &str, wanted: &str) -> bool {
        let is_shortened = || {
            let (Some(given), Some(wanted)) = (given.strip_prefix("--"), wanted.strip_prefix("--"))
            else {
                return false;
            };
            TAKES_SHORTENED_NAMES.contains(&self.program) && abbreviates(given, wanted)
        };
        // Go's programs take `--auto-approve` for `-auto-approve`.
        let is_same_name = || {
            NAMES_AFTER_ONE_DASH.contains(&self.program)
                && given.starts_with('-')
                && given.trim_start_matches('-') == wanted.trim_start_matches('-')
        };
        given == wanted || is_shortened() || is_same_name()
    }

    /// Whether the option `word` is one or more options of one letter.
    fn is_letters(&self, word: &str) -> bool {
        !word.starts_with("--")
            && word.starts_with('-')
            && !NAMES_AFTER_ONE_DASH.contains(&self.program)
    }

    /// The letters of `word` up to one that takes a value, and the value that follows in the same
    /// word, as in `-nprod`.
    fn letter_with_value<'word>(&self, word: &'word str) -> Option<(&'word str, &'word str)> {
        let takes_value = |letter| self.table.short.contains(letter);
        let at = word.find(takes_value).filter(|_| self.is_letters(word))?;
        let (option, value) = word.split_at(at + 1);
        (!value.is_empty()).then(|| (option, value.trim_start_matches('=')))
    }

    /// Whether `arguments` give each letter of `wanted`, and its value to the last one.
    fn gives_letters(&self, arguments: &[Word], wanted: &WantedOption<'_>) -> bool {
        let mut given: Vec<(char, Option<&str>)> = Vec::new();
        for (at, word) in arguments.iter().enumerate() {
            let Some(word) = word.as_deref().filter(|word| self.is_letters(word)) else {
                continue;
            };
            let next = arguments.get(at + 1).and_then(Option::as_deref);
            for (index, letter) in word.char_indices().skip(1) {
                let rest = &word[index + letter.len_utf8()..];
                let value = if rest.is_empty() { next } else { Some(rest) };
                given.push((letter, value.map(|value| value.trim_start_matches('='))));
                if self.table.short.contains(letter) || self.value_letters.contains(letter) {
                    break;
                }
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
