//! What the command of the user's check tells by its exit code: when a pipe would hide a failure,
//! and when it can never fail.

use std::borrow::Cow;

use brush_parser::ast::{
    AndOr, AndOrList, Command, CommandPrefixOrSuffixItem, CompoundCommand, CompoundList,
    CompoundListItem, Pipeline, SeparatorOperator, SimpleCommand, SourceLocation,
};

use crate::command_walk::{Pipes, on_a_large_stack, parse, walk_command};
use crate::project_runner::started_program;
use crate::work_check::work_checks;

/// Programs that exit with 0 whatever they are given.
const ALWAYS_WORK: [&str; 3] = [":", "echo", "true"];

/// Programs that exit with 0 when they only read from a pipe.
const WORK_ON_A_PIPE: [&str; 5] = ["cat", "head", "tail", "tee", "wc"];

/// The bash commands that can end a command before its last part, or change how it ends.
const CHANGE_THE_END: [&str; 9] = [
    ".", "eval", "exec", "exit", "return", "set", "shopt", "source", "trap",
];

/// Why a command is no use as a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckFault {
    /// It exits with 0 whatever happens.
    NeverFails {
        /// The last command in it, which always works, as `head -5` in `pytest | head -5`.
        last: String,
        /// The check without what hides a failure, as `pytest`, or none when Halter can't tell which
        /// part is the one that checks.
        instead: Option<String>,
    },
    /// A pipe in it hides whether a program failed, where Halter can't set `pipefail` for it.
    HidesAFailure {
        /// The program at the end of that pipe, as `tail`.
        reader: String,
    },
}

/// What is wrong with `command` as a check, or none when it is fine or when Halter can't tell.
#[must_use]
pub fn check_fault(command: &str) -> Option<CheckFault> {
    let walk = walk_command(command);
    let changes_the_end = walk
        .calls
        .iter()
        .any(|call| CHANGE_THE_END.contains(&started_program(call)));
    let never_fails = (!changes_the_end)
        .then(|| never_fails(command, needs_pipefail_for(&walk.pipes)))
        .flatten();
    never_fails.or_else(|| {
        let Pipes {
            some_do_more,
            hides_a_failure,
            hides_one_in_another_shell,
            ..
        } = walk.pipes;
        let reader = hides_a_failure
            .filter(|_| some_do_more)
            .or(hides_one_in_another_shell)?;
        Some(CheckFault::HidesAFailure { reader })
    })
}

/// That `command` can never fail when it runs with or without `pipefail`, or none when it can.
fn never_fails(command: &str, pipefail: bool) -> Option<CheckFault> {
    let (last, instead) = on_a_large_stack(|| {
        let mut lists = parse(command).ok()?.complete_commands;
        if !list_always_works(lists.last()?, pipefail) {
            return None;
        }
        let last = without_separators(&command[start_of_last_command(&lists)?..]);
        let mut left = command;
        while lists
            .last()
            .is_some_and(|list| list_always_works(list, pipefail))
        {
            let Some(start) = take_last_part(&mut lists, command) else {
                return Some((last, None));
            };
            left = &command[..start];
        }
        Some((last, Some(without_separators(left))))
    })??;
    // Without the pipe it is of no use.
    let instead = instead.map(|left| left.strip_suffix("2>&1").unwrap_or(left).trim_end());
    let can_be_given =
        |left: &&str| !left.is_empty() && !left.contains('\n') && check_fault(left).is_none();
    Some(CheckFault::NeverFails {
        last: last.to_owned(),
        instead: instead.filter(can_be_given).map(str::to_owned),
    })
}

/// Whether the check `command` has to run with `pipefail`. It does when all that reads from its pipes
/// passes on what it is given. Then the program before the pipe is the one that checks, and its exit
/// code would be lost. Any other reader can be what checks, as in `curl ... | grep -q ok`, and with
/// `pipefail` one that stops reading early, such as `head`, fails the program before it.
pub(crate) fn needs_pipefail(command: &str) -> bool {
    needs_pipefail_for(&walk_command(command).pipes)
}

fn needs_pipefail_for(pipes: &Pipes) -> bool {
    pipes.some_pass_on && !pipes.some_do_more
}

/// What bash is given for the check `command`, which runs with or without `pipefail`.
#[must_use]
pub fn as_run(command: &str, pipefail: bool) -> Cow<'_, str> {
    if pipefail {
        // On the same line, so the line numbers in bash's messages stay those of the command.
        Cow::Owned(format!("set -o pipefail; {command}"))
    } else {
        Cow::Borrowed(command)
    }
}

/// `text` without what stands between two commands at its end.
fn without_separators(text: &str) -> &str {
    let mut left = text;
    while let Some(before) =
        left.strip_suffix(|letter: char| letter.is_whitespace() || "|&;".contains(letter))
    {
        // `find` ends in `\;`, which is a word of its own.
        if before.ends_with('\\') {
            break;
        }
        left = before;
    }
    left
}

fn list_always_works(list: &CompoundList, pipefail: bool) -> bool {
    list.0.last().is_some_and(|CompoundListItem(list, end)| {
        matches!(end, SeparatorOperator::Sequence) && and_or_always_works(list, pipefail)
    })
}

fn and_or_always_works(list: &AndOrList, pipefail: bool) -> bool {
    let first = pipeline_always_works(&list.first, pipefail);
    // Whether all so far only went to a folder, which checks nothing by itself.
    let mut only_went = goes_to_a_folder(&list.first);
    list.additional.iter().fold(first, |before, next| {
        let works = pipeline_always_works(pipeline_of(next), pipefail);
        match next {
            AndOr::And(next) => {
                let works = (before || only_went) && works;
                only_went &= goes_to_a_folder(next);
                works
            }
            AndOr::Or(_) => {
                only_went = false;
                before || works
            }
        }
    })
}

/// Whether `pipeline` is only a `cd`, as in `cd api && pytest | head`.
fn goes_to_a_folder(pipeline: &Pipeline) -> bool {
    let [Command::Simple(command)] = pipeline.seq.as_slice() else {
        return false;
    };
    let name = command.word_or_name.as_ref();
    !pipeline.bang && name.is_some_and(|name| name.value == "cd")
}

fn pipeline_of(next: &AndOr) -> &Pipeline {
    match next {
        AndOr::And(pipeline) | AndOr::Or(pipeline) => pipeline,
    }
}

fn pipeline_always_works(pipeline: &Pipeline, pipefail: bool) -> bool {
    let mut parts = pipeline.seq.iter().enumerate();
    let works = |(at, part): (usize, &Command)| command_always_works(part, at > 0, pipefail);
    !pipeline.bang
        && if pipefail {
            parts.all(works)
        } else {
            parts.next_back().is_some_and(works)
        }
}

fn command_always_works(command: &Command, reads_a_pipe: bool, pipefail: bool) -> bool {
    match command {
        Command::Simple(simple) => program_always_works(simple, reads_a_pipe),
        Command::Compound(CompoundCommand::BraceGroup(group), None) => {
            list_always_works(&group.list, pipefail)
        }
        Command::Compound(CompoundCommand::Subshell(subshell), None) => {
            list_always_works(&subshell.list, pipefail)
        }
        Command::Compound(..) | Command::Function(_) => false,
    }
}

/// Whether the program of `command` exits with 0 whatever happens. One that is given a file, a
/// redirect or a variable can fail for that.
fn program_always_works(command: &SimpleCommand, reads_a_pipe: bool) -> bool {
    let (None, Some(name)) = (&command.prefix, &command.word_or_name) else {
        return false;
    };
    let name = name.value.as_str();
    let mut words = command.suffix.iter().flat_map(|suffix| &suffix.0);
    let is_word = |item: &_| matches!(item, CommandPrefixOrSuffixItem::Word(_));
    let is_option = |item: &_| match item {
        CommandPrefixOrSuffixItem::Word(word) => word
            .value
            .starts_with(|first: char| first == '-' || first == '+' || first.is_ascii_digit()),
        _ => false,
    };
    if ALWAYS_WORK.contains(&name) {
        words.all(is_word)
    } else if reads_a_pipe && WORK_ON_A_PIPE.contains(&name) {
        // `tee` writes to the files it is given. The others would read them and not the pipe.
        words.all(|item| is_option(item) || (name == "tee" && is_word(item)))
    } else {
        false
    }
}

/// Where the last command of `lists` starts, as `tail` in `make | tail`.
fn start_of_last_command(lists: &[CompoundList]) -> Option<usize> {
    let CompoundListItem(list, _) = lists.last()?.0.last()?;
    start_of(last_pipeline(list).seq.last()?)
}

/// Takes what always works off the end of `lists`, which were read from `command`: what reads from the
/// last pipe, or else the last command. Returns where that starts, or none when it can hold the
/// program that checks.
fn take_last_part(lists: &mut Vec<CompoundList>, command: &str) -> Option<usize> {
    let list = lists.last_mut()?;
    let CompoundListItem(and_or, _) = list.0.last_mut()?;
    let pipeline = match and_or.additional.last_mut() {
        Some(AndOr::And(pipeline) | AndOr::Or(pipeline)) => pipeline,
        None => &mut and_or.first,
    };
    if let [first, readers @ ..] = pipeline.seq.as_slice()
        && let Some(reader) = readers.first()
    {
        let start = start_of(reader)?;
        // In `curl ... | jq -e .ok | head` it is a program in the middle that checks.
        let only_read = readers
            .iter()
            .all(|reader| command_always_works(reader, true, false));
        let first = without_separators(&command[start_of(first)?..start]);
        if !only_read && work_checks(first).all.is_empty() {
            return None;
        }
        pipeline.seq.truncate(1);
        return Some(start);
    }
    let start = start_of(pipeline.seq.first()?)?;
    if and_or.additional.pop().is_none() {
        list.0.pop();
        if list.0.is_empty() {
            lists.pop();
        }
    }
    Some(start)
}

fn last_pipeline(list: &AndOrList) -> &Pipeline {
    list.additional.last().map_or(&list.first, pipeline_of)
}

fn start_of(command: &Command) -> Option<usize> {
    Some(command.location()?.start.byte_offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_gets_pipefail_for_the_pipes_whose_exit_code_counts() {
        for (check, pipefail) in [
            ("make test | tail", true),
            ("log=$(make test | tail)", true),
            ("log=$(make test | head)", false),
            ("log=$(make test | tail; make list | head)", false),
            ("bash -c 'make test | tail'", false),
            ("make test", false),
        ] {
            assert_eq!(needs_pipefail(check), pipefail, "{check}");
        }
    }
}
