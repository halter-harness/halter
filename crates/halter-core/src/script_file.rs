//! Finds the script files a shell command runs, by the words it is written with, so that a
//! question about the command can show them and an answer can be tied to their bytes.

use crate::command_walk::walk_command;
use crate::wrapper_command::{Word, program_name};

/// The shells whose first file argument is a script they run.
const SHELLS: [&str; 4] = ["sh", "bash", "zsh", "dash"];

/// The paths of the script files `command` runs, as written, each once and in order.
///
/// Three forms name one: a program name with a slash, as in `./run.sh`; the first file after a
/// shell or an interpreter once its own options are skipped; and a path with a slash after
/// `source` or `.`. Only a literal word counts, and nothing after a `cd`, `pushd` or `popd`,
/// since from there a relative path no longer starts at the workspace. Whether each path is a
/// file a command could have written is for the reader of the files to find out.
pub(crate) fn named_script_files(command: &str) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    for call in walk_command(command).calls {
        let Some(Some(first)) = call.words.first() else {
            continue;
        };
        let program = program_name(first);
        if matches!(program, "cd" | "pushd" | "popd") {
            break;
        }
        let mut found = Vec::new();
        if first.contains('/') {
            found.push(first.clone());
        }
        let arguments = &call.words[1..];
        let file = match program {
            "source" | "." => arguments
                .first()
                .and_then(Option::as_ref)
                .filter(|path| path.contains('/'))
                .cloned(),
            _ => interpreter_options(program).and_then(|options| first_file(arguments, &options)),
        };
        found.extend(file);
        for path in found {
            if !named.contains(&path) {
                named.push(path);
            }
        }
    }
    named
}

/// How an interpreter's options read: which ones take the next word, and which ones give it
/// code in place of a file, so that no file follows.
struct InterpreterOptions {
    takes_value: &'static [&'static str],
    no_file: &'static [&'static str],
}

/// The options of `program` when it is a shell or an interpreter that runs a file it is given.
fn interpreter_options(program: &str) -> Option<InterpreterOptions> {
    let options = if SHELLS.contains(&program) {
        InterpreterOptions {
            takes_value: &["-o", "+o", "-O", "+O"],
            no_file: &["-c", "-s", "-i"],
        }
    } else if is_python(program) {
        InterpreterOptions {
            takes_value: &["-W", "-X", "--check-hash-based-pycs"],
            no_file: &["-c", "-m", "-"],
        }
    } else {
        match program {
            "node" => InterpreterOptions {
                takes_value: &["-r", "--require", "--import", "--loader", "--input-type"],
                no_file: &["-e", "--eval", "-p", "--print", "-i", "--interactive", "-"],
            },
            "ruby" => InterpreterOptions {
                takes_value: &["-I", "-r", "-C", "-E", "-F"],
                no_file: &["-e", "-"],
            },
            "perl" => InterpreterOptions {
                takes_value: &["-I", "-M", "-m"],
                no_file: &["-e", "-E", "-"],
            },
            _ => return None,
        }
    };
    Some(options)
}

/// Whether `program` is a Python, such as `python`, `python3` or `python3.12`.
fn is_python(program: &str) -> bool {
    program
        .strip_prefix("python")
        .is_some_and(|version| version.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// The first file among an interpreter's `arguments`, after its options, or none when a word
/// before it is not literal or an option gives the interpreter code in place of a file.
fn first_file(arguments: &[Word], options: &InterpreterOptions) -> Option<String> {
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let word = word.as_ref()?;
        if word == "--" {
            return words.next()?.clone();
        }
        if options.no_file.contains(&word.as_str()) {
            return None;
        }
        if options.takes_value.contains(&word.as_str()) {
            words.next();
            continue;
        }
        // Options packed together, as in `bash -ec`, can hold one that gives code.
        if let Some(letters) = word.strip_prefix('-').filter(|rest| !rest.starts_with('-')) {
            let gives_code = options.no_file.iter().any(|option| {
                option.len() == 2 && option.starts_with('-') && letters.contains(&option[1..])
            });
            if gives_code {
                return None;
            }
            continue;
        }
        if word.starts_with('-') || word.starts_with('+') {
            continue;
        }
        return Some(word.clone());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [&str; 0] = [];

    fn named(command: &str) -> Vec<String> {
        named_script_files(command)
    }

    #[test]
    fn a_program_name_with_a_slash_is_a_script_file() {
        assert_eq!(named("./run.sh --fast"), ["./run.sh"]);
        assert_eq!(named("scripts/deploy prod"), ["scripts/deploy"]);
        assert_eq!(named("ls -la"), NONE);
    }

    #[test]
    fn the_first_file_after_a_shell_or_an_interpreter_is_a_script_file() {
        assert_eq!(named("bash -e -o pipefail build.sh x"), ["build.sh"]);
        assert_eq!(
            named("python3 -u -W ignore cleanup.py --all"),
            ["cleanup.py"]
        );
        assert_eq!(named("python3.12 tool.py"), ["tool.py"]);
        assert_eq!(named("node -r ts-node/register app.js"), ["app.js"]);
        assert_eq!(named("ruby -I lib run.rb"), ["run.rb"]);
        assert_eq!(named("perl -w fix.pl"), ["fix.pl"]);
        assert_eq!(named("sh -- -odd-name.sh"), ["-odd-name.sh"]);
        assert_eq!(named("sudo -u app python job.py"), ["job.py"]);
    }

    #[test]
    fn code_given_in_place_of_a_file_names_none() {
        assert_eq!(named("python -c 'print(1)' x.py"), NONE);
        assert_eq!(named("python -m pytest tests/x.py"), NONE);
        assert_eq!(named("node -e 'x' a.js"), NONE);
        assert_eq!(named("perl -E 'say 1' a.pl"), NONE);
        assert_eq!(named("bash -ec 'true' a.sh"), NONE);
        assert_eq!(named("python"), NONE);
        assert_eq!(named("pythonista run.py"), NONE);
    }

    #[test]
    fn a_shell_given_code_names_the_files_that_code_runs() {
        assert_eq!(named("bash -c './inner.sh'"), ["./inner.sh"]);
    }

    #[test]
    fn source_names_a_file_only_by_a_path_with_a_slash() {
        assert_eq!(named("source ./env.sh && make"), ["./env.sh"]);
        assert_eq!(named(". scripts/env.sh"), ["scripts/env.sh"]);
        assert_eq!(named("source env.sh"), NONE);
    }

    #[test]
    fn a_word_built_at_run_time_names_no_file() {
        assert_eq!(named("python \"$SCRIPT\""), NONE);
        assert_eq!(named("python $OPTS x.py"), NONE);
        assert_eq!(named("$HOME/bin/run.sh"), NONE);
    }

    #[test]
    fn nothing_after_a_change_of_folder_is_named() {
        assert_eq!(named("./a.sh; cd sub && ./b.sh"), ["./a.sh"]);
        assert_eq!(named("pushd sub; python b.py"), NONE);
        assert_eq!(named("(cd sub && ./b.sh)"), NONE);
    }

    #[test]
    fn each_file_is_named_once_in_order() {
        assert_eq!(
            named("./a.sh && bash ./a.sh && python3 b.py | ./a.sh"),
            ["./a.sh", "b.py"]
        );
        assert_eq!(
            named("/usr/bin/python3 job.py"),
            ["/usr/bin/python3", "job.py"]
        );
    }
}
