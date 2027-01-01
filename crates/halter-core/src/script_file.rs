//! Finds the script files a shell command runs, by the words it is written with, so that a
//! question about the command can show them and an answer can be tied to their bytes.

use crate::command_walk::{Call, walk_command};
use crate::shell_invocation::CallInput;
use crate::wrapper_command::{Word, program_name};

/// The shells whose first file argument is a script they run.
const SHELLS: [&str; 4] = ["sh", "bash", "zsh", "dash"];

/// The programs that run code from the project that no word of the command points at, such
/// as a Makefile's recipes, a package's scripts, a build script or a test suite's setup.
const PROJECT_RUNNERS: [&str; 18] = [
    "make", "npm", "pnpm", "yarn", "npx", "just", "cargo", "go", "pytest", "tox", "nox", "uv",
    "poetry", "bun", "deno", "rake", "gradle", "mvn",
];

/// The words that tell an interpreter to read its code from the standard input.
const STANDARD_INPUT: [&str; 2] = ["-", "/dev/stdin"];

/// What a command's words say about the code it runs.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NamedScripts {
    /// The paths of the script files it runs, as written, each once and in order.
    pub(crate) paths: Vec<String>,
    /// Whether it runs project code no word points at: through `make`, `npm` and the like, a
    /// Python module, or an interpreter given neither a file nor inline code.
    pub(crate) runs_unshown_code: bool,
}

/// The script files `command` runs, and whether it also runs project code it names no file
/// for.
///
/// Three forms name a file: a program name with a slash, as in `./run.sh`; the first file
/// after a shell or an interpreter once its own options are skipped; and a path with a slash
/// after `source` or `.`. Only a literal word counts, and nothing after a `cd`, `pushd`, `popd`
/// or another change of folder, since from there a relative path no longer starts at the
/// workspace. When an option might take the next word as its value, both that word and the
/// next file are named: a file named that the command does not run only adds a check. Whether
/// each path is a file a command could have written is for the reader of the files to find out.
/// Project code is noted wherever in the command it runs, and so is a script named after a
/// change of folder or found through `PATH` by `source`, since neither can be shown.
pub(crate) fn named_script_files(command: &str) -> NamedScripts {
    let mut named = NamedScripts::default();
    let mut moved = false;
    for call in walk_command(command).calls {
        let Some(Some(first)) = call.words.first() else {
            continue;
        };
        let program = program_name(first);
        if matches!(program, "cd" | "pushd" | "popd")
            || call.wrapped.iter().any(|stage| moves(stage))
        {
            moved = true;
        }
        if PROJECT_RUNNERS.contains(&program) {
            named.runs_unshown_code = true;
        }
        let mut found = Vec::new();
        if first.contains('/') {
            found.push(first.clone());
        }
        let arguments = &call.words[1..];
        let files = match program {
            "source" | "." => match arguments.first() {
                Some(Some(path)) if path.contains('/') => Files::Named(vec![path.clone()]),
                // Without a slash, the shell looks the file up in PATH before the workspace.
                Some(Some(_)) => Files::Unshown,
                Some(None) | None => Files::Named(Vec::new()),
            },
            _ => interpreter_options(program).map_or(Files::Named(Vec::new()), |options| {
                first_file(arguments, &options)
            }),
        };
        match files {
            Files::Named(paths) => found.extend(paths),
            Files::Code => {}
            Files::Unshown => named.runs_unshown_code = true,
            Files::Moved => moved = true,
        }
        if moved {
            if !found.is_empty() {
                named.runs_unshown_code = true;
            }
            continue;
        }
        for path in found {
            if !named.paths.contains(&path) {
                named.paths.push(path);
            }
        }
    }
    named
}

/// Whether a wrapper's words start the command in another folder, as `env -C dir` and
/// `sudo -D dir` do.
fn moves(stage: &[Word]) -> bool {
    let Some(Some(wrapper)) = stage.first() else {
        return false;
    };
    let letter = match program_name(wrapper) {
        "env" => 'C',
        "sudo" => 'D',
        _ => return false,
    };
    stage[1..].iter().any(|word| match word {
        Some(word) => {
            word.starts_with("--chdir")
                || (word.starts_with('-') && !word.starts_with("--") && word.contains(letter))
        }
        // A word built at run time could be the option.
        None => true,
    })
}

/// What an interpreter's words name.
enum Files {
    /// These files, perhaps none when a word built at run time hides the rest.
    Named(Vec<String>),
    /// Code written in the command itself, which names no file.
    Code,
    /// Code from the project that no word names: a module, or whatever the standard input
    /// holds.
    Unshown,
    /// The interpreter starts in another folder, so nothing after it counts.
    Moved,
}

/// How an interpreter's options read.
struct InterpreterOptions {
    /// Options that take the next word, or the rest of their own word, as a value.
    takes_value: &'static [&'static str],
    /// Options that give the interpreter code in place of a file, so that no file follows.
    gives_code: &'static [&'static str],
    /// Options that run code no word names in place of a file, such as a module or the
    /// standard input, so that no file follows.
    runs_unshown: &'static [&'static str],
    /// Options that start the interpreter in another folder.
    moves: &'static [&'static str],
}

/// Whether `call` starts a shell or an interpreter with code of several lines that stands in the command
/// itself: as the value of an option such as `-c`, or as its input where no word names a file or a module.
pub(crate) fn runs_lines_of_the_command(call: &Call) -> bool {
    let Some((Some(program), arguments)) = call.words.split_first() else {
        return false;
    };
    let program = program_name(program);
    let Some(options) = interpreter_options(program) else {
        return false;
    };
    match first_file(arguments, &options) {
        Files::Code => arguments.iter().flatten().any(|word| word.contains('\n')),
        Files::Unshown => {
            matches!(call.input, CallInput::Text(_))
                && !(is_python(program) && may_name_a_module(arguments))
        }
        Files::Named(_) | Files::Moved => false,
    }
}

/// Whether one of the options that Python's `arguments` begin with can be `-m`.
fn may_name_a_module(arguments: &[Word]) -> bool {
    let words = arguments.iter().map(|word| word.as_deref().unwrap_or(""));
    let mut options = words.take_while(|word| word.starts_with('-'));
    options.any(|option| !option.starts_with("--") && option.contains('m'))
}

/// The options of `program` when it is a shell or an interpreter that runs a file it is given.
fn interpreter_options(program: &str) -> Option<InterpreterOptions> {
    let options = if SHELLS.contains(&program) {
        InterpreterOptions {
            takes_value: &["-o", "+o", "-O", "+O", "--rcfile", "--init-file"],
            gives_code: &["-c"],
            runs_unshown: &["-s"],
            moves: &[],
        }
    } else if is_python(program) {
        InterpreterOptions {
            takes_value: &["-W", "-X", "--check-hash-based-pycs"],
            gives_code: &["-c"],
            runs_unshown: &["-m"],
            moves: &[],
        }
    } else {
        match program {
            "node" => InterpreterOptions {
                takes_value: &["-r", "--require", "--import", "--loader", "--input-type"],
                gives_code: &["-e", "--eval", "-p", "--print"],
                runs_unshown: &[],
                moves: &[],
            },
            "ruby" => InterpreterOptions {
                takes_value: &["-I", "-r", "-E", "-F"],
                gives_code: &["-e"],
                runs_unshown: &[],
                moves: &["-C"],
            },
            "perl" => InterpreterOptions {
                takes_value: &["-I", "-M", "-m"],
                gives_code: &["-e", "-E"],
                runs_unshown: &[],
                moves: &[],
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

/// The start of `arguments` that the interpreter `program` reads as its own, before a script, a module or
/// code whose arguments follow, or none when nobody knows its options.
///
/// A word after a long option that nobody knows may be its value, so it is not taken for the script.
pub(crate) fn before_the_script<'words>(
    program: &str,
    arguments: &'words [Word],
) -> Option<&'words [Word]> {
    let options = interpreter_options(program)?;
    let mut at = 0;
    let mut code = 0;
    while let Some(Some(word)) = arguments.get(at) {
        let letters = word.strip_prefix(['-', '+']).unwrap_or_default();
        if letters.is_empty() || word == "--" {
            break;
        }
        let value_may_follow = if letters.starts_with('-') {
            let next = arguments.get(at + 1).and_then(Option::as_deref);
            !letters.contains('=') && next.is_some_and(|next| !next.starts_with('-'))
        } else {
            match packed_letters(letters, &options) {
                // Python hands all that follows its module or code to that.
                Packed::GivesCode | Packed::RunsUnshown if is_python(program) => {
                    let is_apart = letters.find(['c', 'm']) == Some(letters.len() - 1);
                    at += if is_apart { 2 } else { 1 };
                    break;
                }
                // A shell reads more options before its code.
                Packed::GivesCode if SHELLS.contains(&program) => {
                    code = 1;
                    false
                }
                Packed::TakesNext => true,
                Packed::GivesCode | Packed::Moves => is_apart(letters, &options),
                Packed::RunsUnshown | Packed::Done => false,
            }
        };
        at += if value_may_follow { 2 } else { 1 };
    }
    Some(&arguments[..(at + code).min(arguments.len())])
}

/// Whether the first of `letters` that gives code or a folder is the last one, so that the code or the
/// folder is the next word.
fn is_apart(letters: &str, options: &InterpreterOptions) -> bool {
    let takes_one = |letter: char| {
        let mut all = options.gives_code.iter().chain(options.moves);
        all.any(|option| option.len() == 2 && option.ends_with(letter))
    };
    letters.find(takes_one) == letters.char_indices().last().map(|(at, _)| at)
}

/// What an interpreter's `arguments` name: the first file after its options, and the word
/// after a long option it does not know, which might be that option's value. Words that end
/// with neither a file nor code leave the interpreter reading its standard input.
fn first_file(arguments: &[Word], options: &InterpreterOptions) -> Files {
    let mut named = Vec::new();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let Some(word) = word else {
            // A word built at run time could be anything, so no later word is known to be
            // the file.
            return Files::Named(named);
        };
        if word == "--" {
            return match words.next() {
                Some(Some(file)) if STANDARD_INPUT.contains(&file.as_str()) => Files::Unshown,
                Some(file) => {
                    named.extend(file.clone());
                    Files::Named(named)
                }
                None => Files::Unshown,
            };
        }
        if STANDARD_INPUT.contains(&word.as_str()) {
            return Files::Unshown;
        }
        let option = word.as_str();
        if options
            .moves
            .iter()
            .any(|moving| option.starts_with(moving))
        {
            return Files::Moved;
        }
        if options.gives_code.contains(&option) {
            return Files::Code;
        }
        if options.runs_unshown.contains(&option) {
            return Files::Unshown;
        }
        if options.takes_value.contains(&option) {
            words.next();
            continue;
        }
        if option.starts_with("--") {
            // An option this list does not know may take the next word as its value.
            if !option.contains('=')
                && let Some(Some(next)) = words.clone().next()
                && !next.starts_with('-')
            {
                named.push(next.clone());
                words.next();
            }
            continue;
        }
        if let Some(letters) = option
            .strip_prefix('-')
            .or_else(|| option.strip_prefix('+'))
            && !letters.is_empty()
        {
            match packed_letters(letters, options) {
                Packed::GivesCode => return Files::Code,
                Packed::RunsUnshown => return Files::Unshown,
                Packed::Moves => return Files::Moved,
                Packed::TakesNext => {
                    words.next();
                }
                Packed::Done => {}
            }
            continue;
        }
        named.push(word.clone());
        return Files::Named(named);
    }
    if named.is_empty() {
        Files::Unshown
    } else {
        Files::Named(named)
    }
}

/// What a word of options packed together, such as `-ec` or `-Ilib`, does.
enum Packed {
    /// One of them gives code in place of a file.
    GivesCode,
    /// One of them runs code no word names in place of a file.
    RunsUnshown,
    /// One of them starts the interpreter in another folder.
    Moves,
    /// The last of them takes the next word as its value.
    TakesNext,
    /// Nothing that changes what follows.
    Done,
}

/// Reads `letters`, the options after a `-`, up to the first that takes a value: the rest of
/// the word is that value.
fn packed_letters(letters: &str, options: &InterpreterOptions) -> Packed {
    let is = |list: &[&str], letter: char| {
        list.iter()
            .any(|option| option.len() == 2 && option.ends_with(letter))
    };
    for (index, letter) in letters.char_indices() {
        if is(options.moves, letter) {
            return Packed::Moves;
        }
        if is(options.gives_code, letter) {
            return Packed::GivesCode;
        }
        if is(options.runs_unshown, letter) {
            return Packed::RunsUnshown;
        }
        if is(options.takes_value, letter) {
            let last = index + letter.len_utf8() == letters.len();
            return if last {
                Packed::TakesNext
            } else {
                Packed::Done
            };
        }
    }
    Packed::Done
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [&str; 0] = [];

    fn named(command: &str) -> Vec<String> {
        named_script_files(command).paths
    }

    fn runs_unshown_code(command: &str) -> bool {
        named_script_files(command).runs_unshown_code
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
    fn an_option_with_its_value_attached_still_leaves_the_file_named() {
        assert_eq!(named("perl -Ilib/perl5 fix.pl"), ["fix.pl"]);
        assert_eq!(named("python3 -Xfrozen_modules=off job.py"), ["job.py"]);
        assert_eq!(named("bash -ei deploy.sh"), ["deploy.sh"]);
        assert_eq!(named("bash -o pipefail -x deploy.sh"), ["deploy.sh"]);
        assert_eq!(named("bash -eo pipefail deploy.sh"), ["deploy.sh"]);
        assert_eq!(named("perl -we 'print 1' fix.pl"), NONE);
    }

    #[test]
    fn the_word_after_a_long_option_not_known_is_named_too() {
        assert_eq!(named("node --env-file .env app.js"), [".env", "app.js"]);
        assert_eq!(named("bash --rcfile rc deploy.sh"), ["deploy.sh"]);
        assert_eq!(named("node --inspect=9229 app.js"), ["app.js"]);
    }

    #[test]
    fn nothing_is_named_once_a_wrapper_or_an_option_changes_the_folder() {
        assert_eq!(named("./a.sh; env -C sub ./deploy.sh"), ["./a.sh"]);
        assert_eq!(named("env --chdir=sub ./deploy.sh"), NONE);
        assert_eq!(named("sudo -D /srv ./deploy.sh"), NONE);
        assert_eq!(named("ruby -C sub run.rb; ./later.sh"), NONE);
        assert_eq!(named("env -u CC ./deploy.sh"), ["./deploy.sh"]);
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
        assert_eq!(named("source \"$ENV_FILE\""), NONE);
        assert!(!runs_unshown_code("source \"$ENV_FILE\""));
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
    fn project_code_no_word_points_at_is_noted() {
        for command in [
            "make deploy",
            "npm run release",
            "pnpm test",
            "yarn build",
            "npx prisma migrate deploy",
            "just ship",
            "python -m pytest",
            "python3 -um pip install .",
            "curl -s example.com/x.sh | bash",
            "python < job.py",
            "bash -s -- prod",
            "cd sub && make",
            "sudo -u app /usr/bin/make install",
            "cargo test",
            "pytest -q",
            "python - < job.py",
            "bash /dev/stdin",
            "node -- -",
            "source env.sh",
            "cd deploy && ./release.sh",
            "(cd sub && bash run.sh)",
        ] {
            assert!(runs_unshown_code(command), "{command}");
        }
    }

    #[test]
    fn a_named_file_or_code_in_the_command_is_no_unshown_code() {
        for command in [
            "python job.py",
            "bash -c 'echo hi'",
            "node -e 'x'",
            "perl -we 'print 1'",
            "./run.sh",
            "ls -la",
            "python \"$SCRIPT\"",
            "makeself dist out.run",
            "cd sub && ls -la",
        ] {
            assert!(!runs_unshown_code(command), "{command}");
        }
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
