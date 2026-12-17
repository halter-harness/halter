//! Commands that run the command written after them, such as `sudo` and `timeout`, and how the
//! gate finds that command.

use crate::approval::UnreadableReason;

/// A word of a command: its text, or `None` when bash builds it at run time.
pub(crate) type Word = Option<String>;

/// What a wrapper hands over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LookThrough {
    /// The words of the command that really runs, with the variables the wrappers set for it.
    Command {
        /// The command's words, its name first.
        words: Vec<Word>,
        /// The variables set for it, such as `PGHOST=db env psql`'s.
        assignments: Vec<(String, Word)>,
    },
    /// The wrapper runs no command, as with `command -v terraform`.
    Nothing,
    /// The command that runs can't be told from the words.
    Unreadable(UnreadableReason),
}

/// The name a command is known by: the last part of its path.
pub(crate) fn program_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// Finds the command a call really runs once every wrapper in front of it is looked through.
pub(crate) fn look_through(words: Vec<Word>) -> LookThrough {
    let mut words = words;
    let mut assignments = Vec::new();
    loop {
        let Some(first) = words.first() else {
            return LookThrough::Nothing;
        };
        let Some(name) = first.as_deref() else {
            return LookThrough::Unreadable(UnreadableReason::WordNotLiteral);
        };
        let Some(wrapper) = wrapper(program_name(name)) else {
            return LookThrough::Command { words, assignments };
        };
        match hand_over(wrapper, &words[1..]) {
            HandOver::Command { start, set } => {
                assignments.extend(set);
                words.drain(..=start);
            }
            HandOver::Script(script) => {
                words = vec![Some("sh".to_owned()), Some("-c".to_owned()), Some(script)];
            }
            HandOver::Nothing => return LookThrough::Nothing,
            HandOver::Unreadable(reason) => return LookThrough::Unreadable(reason),
        }
    }
}

/// The wrappers the gate looks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrapper {
    Sudo,
    Env,
    Command,
    Builtin,
    Exec,
    Nohup,
    Time,
    Timeout,
    Nice,
    Ionice,
    Stdbuf,
    Setsid,
    Flock,
    Noglob,
}

fn wrapper(name: &str) -> Option<Wrapper> {
    Some(match name {
        "sudo" => Wrapper::Sudo,
        "env" => Wrapper::Env,
        "command" => Wrapper::Command,
        "builtin" => Wrapper::Builtin,
        "exec" => Wrapper::Exec,
        "nohup" => Wrapper::Nohup,
        "time" => Wrapper::Time,
        "timeout" => Wrapper::Timeout,
        "nice" => Wrapper::Nice,
        "ionice" => Wrapper::Ionice,
        "stdbuf" => Wrapper::Stdbuf,
        "setsid" => Wrapper::Setsid,
        "flock" => Wrapper::Flock,
        "noglob" => Wrapper::Noglob,
        _ => return None,
    })
}

/// Where the wrapped command starts among the wrapper's arguments.
enum HandOver {
    /// At this index, with these variables set for it.
    Command {
        start: usize,
        set: Vec<(String, Word)>,
    },
    /// A script string run by `sh -c`, as `flock -c` takes.
    Script(String),
    Nothing,
    Unreadable(UnreadableReason),
}

/// The options of one wrapper: which take a value, and which mean it runs no command.
struct Options {
    short_with_value: &'static str,
    long_with_value: &'static [&'static str],
    short_without_command: &'static str,
    long_without_command: &'static [&'static str],
}

const NO_OPTIONS: Options = Options {
    short_with_value: "",
    long_with_value: &[],
    short_without_command: "",
    long_without_command: &[],
};

fn options(wrapper: Wrapper) -> Options {
    match wrapper {
        Wrapper::Sudo => Options {
            short_with_value: "CDRTUghprtu",
            long_with_value: &[
                "chdir",
                "chroot",
                "close-from",
                "command-timeout",
                "group",
                "host",
                "other-user",
                "prompt",
                "role",
                "type",
                "user",
            ],
            short_without_command: "KVehklv",
            long_without_command: &["edit", "help", "list", "remove-timestamp", "validate"],
        },
        Wrapper::Env => Options {
            short_with_value: "CPSu",
            long_with_value: &["chdir", "split-string", "unset"],
            ..NO_OPTIONS
        },
        Wrapper::Command => Options {
            short_without_command: "Vv",
            ..NO_OPTIONS
        },
        Wrapper::Exec => Options {
            short_with_value: "a",
            ..NO_OPTIONS
        },
        Wrapper::Time => Options {
            short_with_value: "fo",
            long_with_value: &["format", "output"],
            ..NO_OPTIONS
        },
        Wrapper::Timeout => Options {
            short_with_value: "ks",
            long_with_value: &["kill-after", "signal"],
            ..NO_OPTIONS
        },
        Wrapper::Nice => Options {
            short_with_value: "n",
            long_with_value: &["adjustment"],
            ..NO_OPTIONS
        },
        Wrapper::Ionice => Options {
            short_with_value: "cn",
            long_with_value: &["class", "classdata"],
            short_without_command: "pPu",
            long_without_command: &["pid", "pgid", "uid"],
        },
        Wrapper::Stdbuf => Options {
            short_with_value: "eio",
            long_with_value: &["error", "input", "output"],
            ..NO_OPTIONS
        },
        Wrapper::Flock => Options {
            short_with_value: "Ewc",
            long_with_value: &["command", "conflict-exit-code", "timeout", "wait"],
            ..NO_OPTIONS
        },
        Wrapper::Builtin | Wrapper::Nohup | Wrapper::Setsid | Wrapper::Noglob => NO_OPTIONS,
    }
}

/// One option the wrapper was given, as far as the gate needs it.
enum Seen {
    /// Ordinary options end here, at this index.
    End(usize),
    /// An option that means no command runs.
    NoCommand,
    /// An option word bash builds at run time.
    Unknown,
}

/// Skips the wrapper's options and returns the index of its first other argument, noting each
/// option that takes a value in `values`.
fn skip_options(options: &Options, arguments: &[Word], values: &mut Vec<(String, Word)>) -> Seen {
    let mut index = 0;
    while let Some(word) = arguments.get(index) {
        let Some(word) = word.as_deref() else {
            return Seen::Unknown;
        };
        if word == "--" {
            return Seen::End(index + 1);
        }
        if let Some(long) = word.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (long, None),
            };
            if options.long_without_command.contains(&name) {
                return Seen::NoCommand;
            }
            if options.long_with_value.contains(&name) {
                if let Some(value) = inline {
                    values.push((name.to_owned(), Some(value)));
                } else {
                    index += 1;
                    values.push((name.to_owned(), arguments.get(index).cloned().flatten()));
                }
            }
        } else if let Some(cluster) = word.strip_prefix('-').filter(|cluster| !cluster.is_empty()) {
            for (at, letter) in cluster.char_indices() {
                if options.short_without_command.contains(letter) {
                    return Seen::NoCommand;
                }
                if options.short_with_value.contains(letter) {
                    let rest = &cluster[at + letter.len_utf8()..];
                    if rest.is_empty() {
                        index += 1;
                        values.push((letter.to_string(), arguments.get(index).cloned().flatten()));
                    } else {
                        values.push((letter.to_string(), Some(rest.to_owned())));
                    }
                    break;
                }
            }
        } else {
            return Seen::End(index);
        }
        index += 1;
    }
    Seen::End(index)
}

/// Variables written as `NAME=value` in front of the command, as `env` and `sudo` take them.
fn take_assignments(arguments: &[Word], start: usize) -> (usize, Vec<(String, Word)>) {
    let mut index = start;
    let mut set = Vec::new();
    while let Some(Some(word)) = arguments.get(index) {
        let Some((name, value)) = word.split_once('=') else {
            break;
        };
        if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) {
            break;
        }
        set.push((name.to_owned(), Some(value.to_owned())));
        index += 1;
    }
    (index, set)
}

fn hand_over(wrapper: Wrapper, arguments: &[Word]) -> HandOver {
    let mut values = Vec::new();
    let start = match skip_options(&options(wrapper), arguments, &mut values) {
        Seen::End(start) => start,
        Seen::NoCommand => return HandOver::Nothing,
        Seen::Unknown => return HandOver::Unreadable(UnreadableReason::WordNotLiteral),
    };
    let (start, set) = match wrapper {
        Wrapper::Env => {
            if values
                .iter()
                .any(|(name, _)| name == "S" || name == "split-string")
            {
                return HandOver::Unreadable(UnreadableReason::RunsBuiltText);
            }
            take_assignments(arguments, start)
        }
        Wrapper::Sudo => take_assignments(arguments, start),
        // The duration comes before the command.
        Wrapper::Timeout => (start + 1, Vec::new()),
        Wrapper::Flock => return flock_command(arguments, start, &values),
        Wrapper::Command
        | Wrapper::Builtin
        | Wrapper::Exec
        | Wrapper::Nohup
        | Wrapper::Time
        | Wrapper::Nice
        | Wrapper::Ionice
        | Wrapper::Stdbuf
        | Wrapper::Setsid
        | Wrapper::Noglob => (start, Vec::new()),
    };
    if start >= arguments.len() {
        return HandOver::Nothing;
    }
    // `start` counts from the wrapper's first argument; the caller counts from its name.
    HandOver::Command { start, set }
}

/// `flock FILE COMMAND...`, or `flock FILE -c SCRIPT`, or `flock -c SCRIPT FILE`.
fn flock_command(arguments: &[Word], start: usize, values: &[(String, Word)]) -> HandOver {
    let script = values
        .iter()
        .find(|(name, _)| name == "c" || name == "command")
        .map(|(_, script)| script.clone());
    let after_file = start + 1;
    let script = script.or_else(|| match arguments.get(after_file) {
        Some(Some(flag)) if flag == "-c" || flag == "--command" => {
            Some(arguments.get(after_file + 1).cloned().flatten())
        }
        _ => None,
    });
    match script {
        Some(Some(script)) => HandOver::Script(script),
        Some(None) => HandOver::Unreadable(UnreadableReason::RunsBuiltText),
        None if after_file < arguments.len() => HandOver::Command {
            start: after_file,
            set: Vec::new(),
        },
        None => HandOver::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<Word> {
        text.split(' ').map(|word| Some(word.to_owned())).collect()
    }

    fn command_of(text: &str) -> Vec<String> {
        match look_through(words(text)) {
            LookThrough::Command { words, .. } => words.into_iter().map(Option::unwrap).collect(),
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn each_wrapper_hands_over_the_command_after_it() {
        for text in [
            "sudo -u root -E terraform destroy",
            "sudo --user=root -- terraform destroy",
            "env -i TF_LOG=1 terraform destroy",
            "env -u HOME --chdir /tmp terraform destroy",
            "command -p terraform destroy",
            "builtin terraform destroy",
            "exec -a name terraform destroy",
            "nohup terraform destroy",
            "time -f %e terraform destroy",
            "timeout -k 5 --signal=KILL 60 terraform destroy",
            "nice -n 10 terraform destroy",
            "nice -10 terraform destroy",
            "ionice -c 3 terraform destroy",
            "stdbuf -oL -e 0 terraform destroy",
            "setsid -w terraform destroy",
            "flock -w 3 /tmp/lock terraform destroy",
            "noglob terraform destroy",
            "/usr/bin/sudo /usr/bin/env nice timeout 5 terraform destroy",
        ] {
            let found = command_of(text);
            assert_eq!(found, ["terraform", "destroy"], "{text}");
        }
    }

    #[test]
    fn variables_set_by_a_wrapper_go_with_the_command() {
        let LookThrough::Command { assignments, .. } =
            look_through(words("env PGHOST=db.example sudo PGPORT=5 psql"))
        else {
            panic!()
        };
        assert_eq!(
            assignments,
            [
                ("PGHOST".to_owned(), Some("db.example".to_owned())),
                ("PGPORT".to_owned(), Some("5".to_owned())),
            ]
        );
    }

    #[test]
    fn a_flock_script_runs_in_sh() {
        assert_eq!(command_of("flock /tmp/lock -c x"), ["sh", "-c", "x"]);
        assert_eq!(command_of("flock -c x /tmp/lock"), ["sh", "-c", "x"]);
    }

    #[test]
    fn a_wrapper_that_runs_nothing_hands_over_nothing() {
        for text in [
            "command -v terraform",
            "sudo -l terraform",
            "sudo -k",
            "env",
            "env A=1",
            "ionice -p 42",
            "timeout 5",
        ] {
            assert_eq!(look_through(words(text)), LookThrough::Nothing, "{text}");
        }
    }

    #[test]
    fn a_command_name_bash_builds_is_unreadable() {
        let mut built = words("sudo -u");
        built.push(None);
        built.extend(words("terraform destroy"));
        let LookThrough::Command { words: found, .. } = look_through(built) else {
            panic!("a built option value still leaves the command readable")
        };
        assert_eq!(found, words("terraform destroy"));
        let mut built = words("sudo");
        built.push(None);
        built.push(Some("x".to_owned()));
        assert_eq!(
            look_through(built),
            LookThrough::Unreadable(UnreadableReason::WordNotLiteral)
        );
        let mut built = words("sudo");
        built.push(None);
        assert_eq!(
            look_through(built),
            LookThrough::Unreadable(UnreadableReason::WordNotLiteral)
        );
        assert_eq!(
            look_through(words("env -S x")),
            LookThrough::Unreadable(UnreadableReason::RunsBuiltText)
        );
    }
}
