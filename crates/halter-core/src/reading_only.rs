//! Tells whether a command that shows something has no way to do more than read.

use crate::command_walk::{Call, Walk};
use crate::shell_invocation::CallInput;
use crate::tool_arguments::{UnknownOption, ValueOptions, option_values, positionals};
use crate::wrapper_command::Word;

/// Programs that only read, whatever stands behind them.
const READING_PROGRAMS: [&str; 28] = [
    "basename", "cat", "cmp", "column", "cut", "df", "diff", "dirname", "du", "echo", "egrep",
    "fd", "fgrep", "grep", "head", "hexdump", "jq", "ls", "nl", "od", "pwd", "readlink",
    "realpath", "stat", "tac", "tail", "tr", "wc",
];

/// The git commands that only read and start no program that their options name.
const READING_VERBS: [&str; 9] = [
    "blame",
    "branch",
    "diff",
    "log",
    "ls-files",
    "rev-parse",
    "show",
    "stash",
    "status",
];

/// The options of `sed` that leave its files as they are and take no script from a file.
const SED_OPTIONS: [&str; 7] = ["-n", "-e", "-E", "-r", "-ne", "-nE", "-nr"];

/// Whether each call in `walk`, which all only show something, has no way to do more than read. It is
/// strict: a call that it does not know well, that reads from a file which is not among its words, that is
/// repeated, or whose words bash builds counts as one that can. So does one with a wildcard, since the
/// name of a file can look like an option.
pub(crate) fn only_reads(walk: &Walk) -> bool {
    walk.unreadable.is_empty() && walk.set_variables.is_empty() && walk.calls.iter().all(reads)
}

fn reads(call: &Call) -> bool {
    let is_as_written = call.wrapped.is_empty()
        && call.assignments.is_empty()
        && call.passed_on.is_empty()
        && call.input != CallInput::File
        && !call.is_repeated
        && call.words.iter().all(Option::is_some);
    let Some((Some(program), rest)) = call.words.split_first() else {
        return false;
    };
    let has = |starts: &[&str]| {
        let mut words = rest.iter().flatten();
        words.any(|word| starts.iter().any(|start| word.starts_with(start)))
    };
    // A path instead of a name can lead to any program.
    is_as_written
        && match program.as_str() {
            "find" => !has(&["-exec", "-ok", "-fprint", "-fls"]),
            "git" => git_reads(rest),
            "rg" => !has(&["--pre", "--hostname-bin"]),
            "sed" => sed_reads(rest),
            // It takes the start of a long option for the whole of it.
            "sort" => !has(&["--co", "--o"]),
            "uniq" => rest.iter().flatten().all(|word| word.starts_with('-')),
            program => READING_PROGRAMS.contains(&program),
        }
}

fn has_short(words: &[Word], letter: char) -> bool {
    let mut words = words.iter().flatten();
    words.any(|word| word.starts_with('-') && !word.starts_with("--") && word.contains(letter))
}

fn git_reads(rest: &[Word]) -> bool {
    let rest = match rest {
        [Some(option), rest @ ..] if option == "--no-pager" => rest,
        rest => rest,
    };
    let Some((Some(verb), rest)) = rest.split_first() else {
        return false;
    };
    let opens = |word: &String| word.starts_with("--op");
    match verb.as_str() {
        "grep" => !has_short(rest, 'O') && !rest.iter().flatten().any(opens),
        verb => READING_VERBS.contains(&verb),
    }
}

fn sed_reads(rest: &[Word]) -> bool {
    let options = ValueOptions {
        short: "e",
        long: &[],
        single_dash_long: false,
    };
    let mut flags = rest.iter().flatten().filter(|word| word.starts_with('-'));
    let mut scripts = option_values(rest, &options, &["e"]);
    if scripts.is_empty() {
        let others = positionals(rest, &options, UnknownOption::Flag);
        scripts.extend(others.into_iter().take(1));
    }
    flags.all(|flag| SED_OPTIONS.contains(&flag.as_str()))
        && !scripts.is_empty()
        && scripts.iter().all(only_prints)
}

/// Whether the `script` for `sed` has only lines, patterns between slashes, and the commands that print,
/// delete and stop.
fn only_prints(script: &Word) -> bool {
    let Some(script) = script else {
        return false;
    };
    // Every second piece stands between two slashes, as long as none of them is a slash to search for.
    let mut outside = script.split('/').step_by(2);
    !script.contains(r"\/")
        && outside.all(|piece| {
            piece
                .chars()
                .all(|sign| "0123456789,;$!+~ {}pdqn=".contains(sign))
        })
}

#[cfg(test)]
mod tests {
    use super::only_reads;
    use crate::command_walk::walk_command;

    #[test]
    fn a_command_that_reads_in_a_known_way_only_reads() {
        for command in [
            "cat a.py src/b.py | head -5",
            "ls -la && echo done",
            "sed -n '1,80p' a.py",
            "sed -n -e '/def leap/,/return/p' -e '$p' a.py",
            "nl a.py | sed '5,9!d;20q'",
            "rg -n 'leap year' src | sort -u | uniq -c",
            "find . -name '*.py' -not -path './old/*'",
            "git --no-pager log --oneline",
            "git diff main..HEAD",
            "git grep -n leap",
        ] {
            assert!(only_reads(&walk_command(command)), "{command}");
        }
    }

    #[test]
    fn a_command_with_a_way_to_do_more_does_not_only_read() {
        for command in [
            // Starts a program that it names.
            "awk 'BEGIN {system(\"make\")}'",
            "sed '1e make' a.py",
            "sed 's/a/b/e' a.py",
            r"sed '/x\//e make/' a.py",
            "sed -n -e 1p -e '2e make' a.py",
            "sed -f script.sed a.py",
            "rg --pre ./x leap",
            "rg --hostname-bin=./x leap",
            "sort --compress-program=./x a.txt",
            "find . -exec cat {} +",
            "find . -ok cat {} ';'",
            "git grep -O./x leap",
            "git grep --open-files-in-pager=./x leap",
            "git ls-remote --upload-pack=./x .",
            "git -c core.fsmonitor=./x status",
            "./tools/cat a.py",
            "LD_PRELOAD=./x.so cat a.py",
            "PATH=./tools; cat a.py",
            "GIT_CONFIG_GLOBAL=./x git diff",
            "nohup cat a.py",
            // Writes a file.
            "sed '5w b.py' a.py",
            "find . -fprint b.txt",
            "find . -fls b.txt",
            "uniq a.txt b.txt",
            "sort --out=b.txt a.txt",
            "sed --in-pl 5d a.py",
            "sed -I.bak 5d a.py",
            "[ -v 'a[$(make)]' ]",
            "less -o b.txt a.txt",
            // Does not say in its words what it reads.
            "cat < /etc/passwd",
            "cat $file",
            "cat \"$HOME/notes\"",
            "sed $how 1p a.py",
            "find . $(echo -delete)",
            "rg leap *",
            "for PATH in ./tools; do ls; done",
            "$program a.py",
            "git",
            "git $verb",
            "sed",
        ] {
            assert!(!only_reads(&walk_command(command)), "{command}");
        }
    }
}
