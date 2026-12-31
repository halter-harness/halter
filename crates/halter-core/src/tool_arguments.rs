//! A tool's arguments split into its options and its other words, so `kubectl -n prod delete`
//! reads like `kubectl delete`.

use crate::wrapper_command::Word;

/// The options of one tool that take the next word as their value.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ValueOptions {
    /// Single letters, as in `-n prod` or `-nprod`.
    pub(crate) short: &'static str,
    /// Long names, as in `--namespace prod` or `--namespace=prod`.
    pub(crate) long: &'static [&'static str],
    /// Whether long names take a single dash, as Go's flag package and Terraform write them:
    /// `-chdir=infra`.
    pub(crate) single_dash_long: bool,
}

/// How to read an option the tool's table does not name, long or short. Every tool gains
/// options over time, so the gate reads a command both ways and a match in either counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnknownOption {
    /// It stands alone.
    Flag,
    /// It takes the next word.
    TakesValue,
}

/// Both readings of an option the table does not name.
pub(crate) const BOTH_READINGS: [UnknownOption; 2] =
    [UnknownOption::Flag, UnknownOption::TakesValue];

/// The words that are not options or their values, in order. Every word after `--` is one.
pub(crate) fn positionals(
    arguments: &[Word],
    options: &ValueOptions,
    unknown: UnknownOption,
) -> Vec<Word> {
    positional_indexes(arguments, options, unknown)
        .into_iter()
        .map(|index| arguments[index].clone())
        .collect()
}

/// Where the first word that is not an option or an option's value stands.
pub(crate) fn first_positional(
    arguments: &[Word],
    options: &ValueOptions,
    unknown: UnknownOption,
) -> Option<usize> {
    positional_indexes(arguments, options, unknown)
        .first()
        .copied()
}

fn positional_indexes(
    arguments: &[Word],
    options: &ValueOptions,
    unknown: UnknownOption,
) -> Vec<usize> {
    let mut found = Vec::new();
    let mut index = 0;
    while let Some(word) = arguments.get(index) {
        let Some(text) = word.as_deref() else {
            found.push(index);
            index += 1;
            continue;
        };
        if text == "--" {
            found.extend(index + 1..arguments.len());
            break;
        }
        match option_value(text, options) {
            None => found.push(index),
            Some(Taken::Inline) => {}
            Some(Taken::Next) => index += 1,
            Some(Taken::Unknown) => {
                if unknown == UnknownOption::TakesValue {
                    index += 1;
                }
            }
        }
        index += 1;
    }
    found
}

/// Whether a long option as written names `name`: in full, or by any start of it, which
/// `getopt_long` and git both accept when no other option starts the same way.
pub(crate) fn abbreviates(written: &str, name: &str) -> bool {
    !written.is_empty() && name.starts_with(written)
}

/// The name in `names` a long option as written stands for, if any.
pub(crate) fn long_name<'name>(written: &str, names: &[&'name str]) -> Option<&'name str> {
    names
        .iter()
        .copied()
        .find(|name| abbreviates(written, name))
}

/// The tool's other words in each reading of the options the table does not name.
pub(crate) fn readings(arguments: &[Word], options: &ValueOptions) -> [Vec<Word>; 2] {
    BOTH_READINGS.map(|unknown| positionals(arguments, options, unknown))
}

/// The values given to the named options, as `-h db`, `-hdb`, `--host db` or `--host=db`. A
/// short option may end a cluster of flags, as in `-qc 'DROP TABLE t'`.
pub(crate) fn option_values(
    arguments: &[Word],
    options: &ValueOptions,
    names: &[&str],
) -> Vec<Word> {
    let mut values = Vec::new();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let Some(text) = word.as_deref() else {
            continue;
        };
        if text == "--" {
            break;
        }
        if let Some(long) = text.strip_prefix("--") {
            match long.split_once('=') {
                Some((name, value)) => {
                    if long_name(name, names).is_some() {
                        values.push(Some(value.to_owned()));
                    }
                }
                None if long_name(long, names).is_some() => {
                    values.push(words.next().cloned().flatten());
                }
                None => {
                    if long_name(long, options.long).is_some() {
                        words.next();
                    }
                }
            }
        } else if let Some(cluster) = text.strip_prefix('-') {
            for (at, letter) in cluster.char_indices() {
                let wanted = names.contains(&letter.to_string().as_str());
                if wanted || options.short.contains(letter) {
                    let rest = &cluster[at + letter.len_utf8()..];
                    let value = if rest.is_empty() {
                        words.next().cloned().flatten()
                    } else {
                        Some(rest.to_owned())
                    };
                    if wanted {
                        values.push(value);
                    }
                    break;
                }
            }
        }
    }
    values
}

/// Where the words stand that are options themselves, and no option's value.
pub(crate) fn option_indexes(arguments: &[Word], options: &ValueOptions) -> Vec<usize> {
    let mut found = Vec::new();
    let mut index = 0;
    while let Some(word) = arguments.get(index) {
        if word.as_deref() == Some("--") {
            break;
        }
        let taken = word.as_deref().and_then(|text| option_value(text, options));
        if taken.is_some() {
            found.push(index);
        }
        index += if taken == Some(Taken::Next) { 2 } else { 1 };
    }
    found
}

/// What an option word does with the word after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Taken {
    /// It holds its value, or takes none.
    Inline,
    /// It takes the next word.
    Next,
    /// It is not in the table.
    Unknown,
}

/// What `text` does with the word after it when it is an option, or none when it is not one.
pub(crate) fn option_value(text: &str, options: &ValueOptions) -> Option<Taken> {
    if text == "-" || !text.starts_with('-') {
        return None;
    }
    if text.contains('=') {
        return Some(Taken::Inline);
    }
    let long = text
        .strip_prefix("--")
        .or_else(|| text.strip_prefix('-').filter(|_| options.single_dash_long));
    if long.is_some_and(|name| long_name(name, options.long).is_some()) {
        return Some(Taken::Next);
    }
    if text.starts_with("--") {
        return Some(Taken::Unknown);
    }
    let cluster = &text[1..];
    let mut letters = cluster.chars();
    while let Some(letter) = letters.next() {
        if options.short.contains(letter) {
            return Some(if letters.as_str().is_empty() {
                Taken::Next
            } else {
                Taken::Inline
            });
        }
    }
    Some(Taken::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KUBECTL: ValueOptions = ValueOptions {
        short: "ns",
        long: &["namespace", "context"],
        single_dash_long: false,
    };

    fn read(text: &str, unknown: UnknownOption) -> Vec<String> {
        let words: Vec<Word> = text.split(' ').map(|word| Some(word.to_owned())).collect();
        positionals(&words, &KUBECTL, unknown)
            .into_iter()
            .map(Option::unwrap)
            .collect()
    }

    #[test]
    fn options_and_their_values_are_skipped() {
        let flag = UnknownOption::Flag;
        assert_eq!(read("-n prod delete pod", flag), ["delete", "pod"]);
        assert_eq!(read("-nprod delete pod", flag), ["delete", "pod"]);
        assert_eq!(read("--namespace prod delete", flag), ["delete"]);
        assert_eq!(read("--namespace=prod delete", flag), ["delete"]);
        assert_eq!(read("--names prod delete", flag), ["delete"]);
        assert_eq!(read("-v delete", flag), ["delete"]);
        assert_eq!(
            read("-v delete", UnknownOption::TakesValue),
            Vec::<String>::new()
        );
        assert_eq!(read("delete -- -n x", flag), ["delete", "-n", "x"]);
    }

    #[test]
    fn the_values_of_named_options_are_found_in_every_form() {
        let words: Vec<Word> = "-x -nprod --context=a -c b --namespace c -qc d -- -c e"
            .split(' ')
            .map(|word| Some(word.to_owned()))
            .collect();
        let table = ValueOptions {
            short: "n",
            long: &["namespace"],
            single_dash_long: false,
        };
        let found = option_values(&words, &table, &["c", "context"]);
        assert_eq!(
            found,
            [
                Some("a".to_owned()),
                Some("b".to_owned()),
                Some("d".to_owned())
            ]
        );
        let short: Vec<Word> = "--cont a --con=b"
            .split(' ')
            .map(|word| Some(word.to_owned()))
            .collect();
        assert_eq!(
            option_values(&short, &table, &["context"]),
            [Some("a".to_owned()), Some("b".to_owned())]
        );
        assert_eq!(
            option_values(&words, &table, &["n", "namespace"]),
            [Some("prod".to_owned()), Some("c".to_owned())]
        );
    }

    #[test]
    fn an_unknown_option_is_read_both_ways() {
        assert_eq!(
            read("--weird x delete", UnknownOption::Flag),
            ["x", "delete"]
        );
        assert_eq!(
            read("--weird x delete", UnknownOption::TakesValue),
            ["delete"]
        );
    }
}
