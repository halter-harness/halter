//! Commands that run the command written after them, such as `sudo` and `timeout`, and how the
//! gate finds that command.

use crate::approval::UnreadableReason;
use crate::tool_arguments::{ValueOptions, long_name};

/// A word of a command: its text, or `None` when bash builds it at run time.
pub(crate) type Word = Option<String>;

/// A call's command once the wrappers in front of it are looked through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LookThrough {
    /// The words as each wrapper in front stood, outermost first, so a rule on `sudo` or
    /// `nohup terraform` still matches.
    pub(crate) wrapped: Vec<Vec<Word>>,
    /// What the last wrapper hands over.
    pub(crate) runs: Runs,
}

/// What really runs behind the wrappers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Runs {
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
    let mut stages = Vec::new();
    loop {
        let Some(first) = words.first() else {
            return LookThrough {
                wrapped: stages,
                runs: Runs::Nothing,
            };
        };
        let Some(name) = first.as_deref() else {
            return LookThrough {
                wrapped: stages,
                runs: Runs::Unreadable(UnreadableReason::WordNotLiteral),
            };
        };
        let Some(wrapper) = wrapper(program_name(name)) else {
            return LookThrough {
                wrapped: stages,
                runs: Runs::Command { words, assignments },
            };
        };
        let handed = hand_over(wrapper, &words[1..]);
        stages.push(words.clone());
        let runs = match handed {
            HandOver::Command { start, set } => {
                assignments.extend(set);
                words.drain(..=start);
                continue;
            }
            HandOver::Script(script) => {
                words = vec![Some("sh".to_owned()), Some("-c".to_owned()), Some(script)];
                continue;
            }
            HandOver::Shell => {
                words = vec![Some("sh".to_owned())];
                continue;
            }
            HandOver::Nothing => Runs::Nothing,
            HandOver::Unreadable(reason) => Runs::Unreadable(reason),
        };
        return LookThrough {
            wrapped: stages,
            runs,
        };
    }
}

/// The wrappers the gate looks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrapper {
    Sudo,
    Doas,
    Su,
    Runuser,
    Busybox,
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
        "doas" => Wrapper::Doas,
        "su" => Wrapper::Su,
        "runuser" => Wrapper::Runuser,
        "busybox" => Wrapper::Busybox,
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
    /// A shell that reads its script from the call's input, as `sudo -s` with no command.
    Shell,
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

/// The options of `program` itself that take a value, when it is a wrapper.
pub(crate) fn wrapper_options(program: &str) -> Option<ValueOptions> {
    let options = options(wrapper(program)?);
    Some(ValueOptions {
        short: options.short_with_value,
        long: options.long_with_value,
        single_dash_long: false,
    })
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
            short_without_command: "KVelv",
            long_without_command: &["edit", "help", "list", "remove-timestamp", "validate"],
        },
        Wrapper::Doas => Options {
            short_with_value: "u",
            short_without_command: "CL",
            ..NO_OPTIONS
        },
        Wrapper::Su | Wrapper::Runuser => Options {
            short_with_value: "cgGsuw",
            long_with_value: &[
                "command",
                "group",
                "supp-group",
                "shell",
                "session-command",
                "user",
                "whitelist-environment",
            ],
            ..NO_OPTIONS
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
        Wrapper::Builtin
        | Wrapper::Nohup
        | Wrapper::Setsid
        | Wrapper::Noglob
        | Wrapper::Busybox => NO_OPTIONS,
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
            if long_name(name, options.long_without_command).is_some() {
                return Seen::NoCommand;
            }
            if let Some(name) = long_name(name, options.long_with_value) {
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
    Seen::End(index.min(arguments.len()))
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
            // GNU env reads a lone `-` as `-i`.
            let start = start
                + arguments[start..]
                    .iter()
                    .take_while(|word| word.as_deref() == Some("-"))
                    .count();
            take_assignments(arguments, start)
        }
        Wrapper::Sudo | Wrapper::Doas => {
            let (start, set) = take_assignments(arguments, start);
            if start >= arguments.len() && starts_a_shell(&arguments[..start]) {
                return HandOver::Shell;
            }
            (start, set)
        }
        Wrapper::Su | Wrapper::Runuser => return user_switch_command(arguments, start, &values),
        // The duration comes before the command.
        Wrapper::Timeout => (start + 1, Vec::new()),
        Wrapper::Flock => return flock_command(arguments, start, &values),
        Wrapper::Command
        | Wrapper::Busybox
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
    HandOver::Command { start, set }
}

/// Whether `sudo` or `doas` was asked for a shell, which with no command reads its script
/// from the call's input.
fn starts_a_shell(options: &[Word]) -> bool {
    options
        .iter()
        .flatten()
        .any(|word| matches!(word.as_str(), "-s" | "-i" | "--shell" | "--login"))
}

/// `su` and `runuser`: a `-c` script anywhere, `runuser -u USER COMMAND...`, or else a shell
/// that reads the call's input.
fn user_switch_command(arguments: &[Word], start: usize, values: &[(String, Word)]) -> HandOver {
    let script = values
        .iter()
        .find(|(name, _)| name == "c" || name == "command" || name == "session-command")
        .map(|(_, script)| script.clone())
        .or_else(|| {
            // util-linux reads options after the user name too, as in `su root -c CMD`.
            arguments[start..]
                .iter()
                .enumerate()
                .find_map(|(at, word)| {
                    let word = word.as_deref()?;
                    if word == "-c" || word == "--command" {
                        return Some(arguments.get(start + at + 1).cloned().flatten());
                    }
                    word.strip_prefix("--command=")
                        .map(|script| Some(script.to_owned()))
                })
        });
    match script {
        Some(Some(script)) => HandOver::Script(script),
        Some(None) => HandOver::Unreadable(UnreadableReason::RunsBuiltText),
        None if values.iter().any(|(name, _)| name == "u" || name == "user")
            && start < arguments.len() =>
        {
            HandOver::Command {
                start,
                set: Vec::new(),
            }
        }
        None => HandOver::Shell,
    }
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
        match look_through(words(text)).runs {
            Runs::Command { words, .. } => words.into_iter().map(Option::unwrap).collect(),
            other => panic!("{text}: {other:?}"),
        }
    }

    fn runs(words: Vec<Word>) -> Runs {
        look_through(words).runs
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
            "sudo -k terraform destroy",
            "sudo -h host.example terraform destroy",
            "env - terraform destroy",
            "env -i - A=1 terraform destroy",
            "doas -u root terraform destroy",
            "runuser -u someone -- terraform destroy",
            "busybox nohup terraform destroy",
            "timeout --sig KILL 60 terraform destroy",
            "env --chd /tmp terraform destroy",
            "nice --adj 5 terraform destroy",
            "sudo --us root terraform destroy",
        ] {
            let found = command_of(text);
            assert_eq!(found, ["terraform", "destroy"], "{text}");
        }
    }

    #[test]
    fn variables_set_by_a_wrapper_go_with_the_command() {
        let Runs::Command { assignments, .. } =
            runs(words("env PGHOST=db.example sudo PGPORT=5 psql"))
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
            "sudo -h",
            "doas -C /etc/doas.conf terraform destroy",
        ] {
            assert_eq!(runs(words(text)), Runs::Nothing, "{text}");
        }
    }

    #[test]
    fn a_command_name_bash_builds_is_unreadable() {
        let mut built = words("sudo -u");
        built.push(None);
        built.extend(words("terraform destroy"));
        let Runs::Command { words: found, .. } = runs(built) else {
            panic!("a built option value still leaves the command readable")
        };
        assert_eq!(found, words("terraform destroy"));
        let mut built = words("sudo");
        built.push(None);
        built.push(Some("x".to_owned()));
        assert_eq!(
            runs(built),
            Runs::Unreadable(UnreadableReason::WordNotLiteral)
        );
        let mut built = words("sudo");
        built.push(None);
        assert_eq!(
            runs(built),
            Runs::Unreadable(UnreadableReason::WordNotLiteral)
        );
        assert_eq!(
            runs(words("env -S x")),
            Runs::Unreadable(UnreadableReason::RunsBuiltText)
        );
        let mut built = words("su -c");
        built.push(None);
        assert_eq!(
            runs(built),
            Runs::Unreadable(UnreadableReason::RunsBuiltText)
        );
    }
}
