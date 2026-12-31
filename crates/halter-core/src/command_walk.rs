//! Parses a shell command and finds every program it starts: in pipes and lists, subshells,
//! substitutions, loop and condition bodies, behind wrappers, and in scripts written for a shell.

use std::collections::BTreeSet;
use std::sync::Arc;

use brush_parser::ast::{
    AndOrList, Assignment, AssignmentValue, Command, CommandPrefixOrSuffixItem, CompoundCommand,
    CompoundList, CompoundListItem, ExtendedTestExpr, IoFileRedirectKind, IoFileRedirectTarget,
    IoRedirect, Pipeline, PipelineOperator, Program, SeparatorOperator, SimpleCommand,
};
use brush_parser::{Parser, ParserOptions, Token};

use crate::approval::UnreadableReason;
use crate::command_result::only_shows;
use crate::git_settings::{
    StartedByGit, is_read_by_git, started_by_arguments, started_by_variables,
};
use crate::project_runner::started_program;
use crate::shell_invocation::{CallInput, ShellScript, shell_script};
use crate::shell_word::{read_expanding_text, read_word};
use crate::wrapper_command::{Runs, Word, look_through, program_name};

/// The longest command the gate parses, in bytes.
pub(crate) const LONGEST_COMMAND: usize = 64 * 1024;

/// How many times text inside a command is read as a command again: a substitution, a script
/// for a shell. The command itself is level 0.
pub(crate) const DEEPEST_LEVEL: usize = 8;

/// The most tokens that open a nested block in one parse, such as `(`, `{` and `if`. The parser
/// recurses once per block, so this bounds its stack, whatever the quoting.
const MOST_OPENING_TOKENS: usize = 200;

/// Programs that pass on the end of what they read. They hide no failure of a program that tells of
/// it in its last lines.
const PROGRAMS_THAT_KEEP_THE_END: [&str; 3] = ["cat", "tail", "tee"];

/// The bash commands that set the variables they are given, also as in `export "NAME=value"`.
const SET_VARIABLES: [&str; 5] = ["declare", "export", "local", "readonly", "typeset"];

/// The most variables one git can be given by what starts it. Each git is read with all of them.
const MOST_VARIABLES_OF_A_GIT: usize = 1_000;

/// The most texts walked because Git starts them. One text counts again for a git with other variables,
/// and a text can set a variable for a git of its own. A real command has one or two.
const MOST_TEXTS_OF_GIT: usize = 64;

/// One simple command: the program it really starts, after the wrappers in front of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    /// The words of the program that really starts, the program first. Empty when the wrappers
    /// start nothing, or when what they start can't be read.
    pub(crate) words: Vec<Word>,
    /// The words as each wrapper in front stood, outermost first.
    pub(crate) wrapped: Vec<Vec<Word>>,
    /// The fixed start of each of its words that ends in a wildcard, as `build/` in `rm build/*`.
    /// The word itself has no text, since bash builds it.
    pub(crate) wildcard_starts: Vec<String>,
    /// Variables set for it alone, as in `PGHOST=db psql`.
    pub(crate) assignments: Vec<(String, Word)>,
    /// Variables set for the programs that start it, outermost first, as for `psql` in
    /// `PGHOST=db bash -c psql`. What runs before it may have set them anew.
    pub(crate) passed_on: Vec<Arc<Vec<(String, Word)>>>,
    /// Where its standard input comes from.
    pub(crate) input: CallInput,
    /// The shells within the command's own that it runs in, outermost first, each by a number of its own.
    /// A `cd` in one of them moves no call outside it.
    pub(crate) shells: Vec<usize>,
    /// Whether a pipe drops its exit code, as it does before its last part without `pipefail`.
    pub(crate) exit_code_is_dropped: bool,
    /// Whether the lines in which it tells of a failure can be missing from the output: a program
    /// after it in its pipes may leave out the end, or its errors go to a file.
    pub(crate) may_hide_its_failure: bool,
    /// Whether it can run more than once, as in a loop.
    pub(crate) is_repeated: bool,
    /// What the whole command does when it fails.
    pub(crate) when_it_fails: WhenItFails,
}

/// What a command does when one of the programs in it fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhenItFails {
    /// It fails too, as far as the walk can tell.
    CommandFails,
    /// It runs what stands after `||`, whose first call is this one, and ends as that does.
    AnotherRuns(usize),
    /// It can go on and end well, as after a `;`, in a loop or in a pipe.
    CanGoUnseen,
}

/// What a shell's pipes without `pipefail` do with the exit codes of the programs in them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Pipes {
    /// Whether all that reads from one of them only passes on what it is given, as `tail` does.
    pub(crate) some_pass_on: bool,
    /// Whether something else reads from one of them, as `grep` and `head` do.
    pub(crate) some_do_more: bool,
    /// The last program of one that only passes on, where that hides more than that there was nothing
    /// to show.
    pub(crate) hides_a_failure: Option<String>,
    /// The same of a shell that this one starts. What is set here does not reach it.
    pub(crate) hides_one_in_another_shell: Option<String>,
}

/// Everything the walk found in a command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Walk {
    /// The programs it starts, in the order they appear.
    pub(crate) calls: Vec<Call>,
    /// Variables the command sets for the rest of its run, as in `export PGHOST=db`, or for a function of
    /// its own, whose programs may stand anywhere.
    pub(crate) set_variables: Vec<(String, Word)>,
    /// The files that its output goes to by a redirect, where their names are known.
    pub(crate) written_to: Vec<String>,
    /// Whether it sets a variable whose name bash builds at run time, as in `export "$NAME=value"`.
    sets_a_built_name: bool,
    /// The functions it writes.
    functions: Vec<String>,
    /// The shells that the walk is in now, and how many it has been in.
    shells: Vec<usize>,
    shells_seen: usize,
    /// Why parts of it could not be read, each reason once.
    pub(crate) unreadable: Vec<UnreadableReason>,
    /// Whether a part of it can be left out though all that ran worked, as after `||` and in a loop or a
    /// condition.
    pub(crate) can_leave_parts_out: bool,
    /// Its own pipes.
    pub(crate) pipes: Pipes,
    /// Whether `pipefail` is set where the walk is.
    pipefail: bool,
}

/// The stack of the thread that parses and walks a command. The parser and the walk recurse
/// once per nested block, and [`MOST_OPENING_TOKENS`] at [`DEEPEST_LEVEL`] fits with room to
/// spare, in a debug build too. Only the pages a walk touches are ever committed.
const WALK_STACK_BYTES: usize = 64 * 1024 * 1024;

/// Walks a whole command, on a thread of its own with a stack large enough for any command the
/// bounds let through. A panic in the parser ends the walk with the command unread.
pub(crate) fn walk_command(command: &str) -> Walk {
    let walked = on_a_large_stack(|| {
        let mut walk = Walk::default();
        walk.walk_text(command, 0);
        walk.share_what_functions_get(0);
        walk.walk_what_git_starts();
        walk
    });
    walked.unwrap_or_else(|| Walk {
        unreadable: vec![UnreadableReason::DoesNotParse],
        ..Walk::default()
    })
}

/// Runs `read` on a thread of its own with a stack large enough for what [`parse`] gives. Returns
/// none when it panicked or no thread could start.
pub(crate) fn on_a_large_stack<T: Send>(read: impl FnOnce() -> T + Send) -> Option<T> {
    std::thread::scope(|scope| {
        let reader = std::thread::Builder::new()
            .name("command-walk".to_owned())
            .stack_size(WALK_STACK_BYTES)
            .spawn_scoped(scope, read);
        reader.ok()?.join().ok()
    })
}

impl Walk {
    fn mark(&mut self, reason: UnreadableReason) {
        if !self.unreadable.contains(&reason) {
            self.unreadable.push(reason);
        }
    }

    /// Counts the variables set for a call of a function, among the calls from the one at `first` on, as
    /// set for the whole command. It comes after the walk of a text, since a function may call one that is
    /// written later.
    fn share_what_functions_get(&mut self, first: usize) {
        let functions: BTreeSet<&str> = self.functions.iter().map(String::as_str).collect();
        let mut shared = BTreeSet::new();
        for call in &self.calls[first..] {
            let name = call.words.first().and_then(Option::as_deref);
            if name.is_some_and(|name| functions.contains(name)) {
                // Many calls can have been passed the same variables.
                let new = call
                    .passed_on
                    .iter()
                    .filter(|set| shared.insert(Arc::as_ptr(set)));
                let variables = new.flat_map(|set| set.iter()).chain(&call.assignments);
                self.set_variables.extend(variables.cloned());
            }
        }
    }

    /// Notes that the calls from the one at `first` on get the variables of the program that starts them.
    fn pass_on(&mut self, first: usize, variables: &[Arc<Vec<(String, Word)>>]) {
        for call in &mut self.calls[first..] {
            call.passed_on.splice(0..0, variables.iter().cloned());
        }
    }

    /// Puts the calls from the one at `first` on before the one at `to`.
    fn move_calls(&mut self, first: usize, to: usize) {
        let moved = self.calls.split_off(first);
        for call in &mut self.calls {
            if let WhenItFails::AnotherRuns(next) = &mut call.when_it_fails
                && *next >= to
            {
                *next += moved.len();
            }
        }
        self.calls.splice(to..to, moved);
    }

    /// Walks the programs that settings and variables have Git start. It comes last, since a
    /// function's git also gets a variable that is set after the function was written. Each text is
    /// walked once with the same variables, so one that starts another git with itself comes to an end.
    fn walk_what_git_starts(&mut self) {
        let for_git = |variables: &[(String, Word)]| -> Vec<(String, Word)> {
            let mut kept = variables.to_vec();
            kept.retain(|(name, _)| is_read_by_git(name));
            kept
        };
        let mut walked = BTreeSet::new();
        let mut shared = Vec::new();
        let mut read_shared = None;
        // The programs in shared variables are read once for each set of variables a git is given.
        let mut read_shared_for = BTreeSet::new();
        let mut at = 0;
        while let Some(call) = self.calls.get(at) {
            at += 1;
            let Some((Some(program), arguments)) = call.words.split_first() else {
                continue;
            };
            if program_name(program) != "git" {
                continue;
            }
            let count = call.passed_on.iter().map(|set| set.len()).sum::<usize>();
            if count + call.assignments.len() > MOST_VARIABLES_OF_A_GIT {
                self.mark(UnreadableReason::RunsBuiltText);
                continue;
            }
            let mut started = started_by_arguments(arguments);
            if self.sets_a_built_name {
                // It may be one that names a program for Git.
                started.push(StartedByGit::Hidden);
            }
            let mut passed_on = call.passed_on.clone();
            let shells = call.shells.clone();
            if !call.assignments.is_empty() {
                passed_on.push(Arc::new(call.assignments.clone()));
            }
            // The text of a setting can set more variables.
            let own: Vec<(String, Word)> = passed_on.iter().flat_map(|set| for_git(set)).collect();
            if read_shared != Some(self.set_variables.len()) {
                read_shared = Some(self.set_variables.len());
                shared = for_git(&self.set_variables);
                read_shared_for.clear();
            }
            let set_for_it: BTreeSet<(String, Word)> = passed_on
                .iter()
                .flat_map(|set| set.iter().cloned())
                .collect();
            if read_shared_for.insert(set_for_it.clone()) {
                started.extend(started_by_variables(&[shared.as_slice(), &own].concat()));
            }
            for started in started {
                match started {
                    StartedByGit::Hidden => self.mark(UnreadableReason::RunsBuiltText),
                    StartedByGit::Text(text) => {
                        if walked.len() == MOST_TEXTS_OF_GIT {
                            self.mark(UnreadableReason::RunsBuiltText);
                        } else if walked.insert((text.clone(), set_for_it.clone())) {
                            let first = self.calls.len();
                            self.shells.clone_from(&shells);
                            self.in_own_shell(|walk| walk.walk_text_apart(&text, 1));
                            self.share_what_functions_get(first);
                            self.pass_on(first, &passed_on);
                            self.move_calls(first, at);
                        }
                    }
                }
            }
        }
    }

    /// Walks what runs in a shell of its own.
    fn in_own_shell(&mut self, walk: impl FnOnce(&mut Walk)) {
        self.shells_seen += 1;
        self.shells.push(self.shells_seen);
        walk(self);
        self.shells.pop();
    }

    fn walk_text(&mut self, text: &str, level: usize) {
        if level > DEEPEST_LEVEL {
            return self.mark(UnreadableReason::TooDeep);
        }
        match parse(text) {
            Ok(program) => {
                let mut newest = self.calls.len();
                for list in &program.complete_commands {
                    self.can_go_unseen(newest);
                    newest = self.calls.len();
                    self.walk_list(list, &CallInput::Inherited, level);
                }
            }
            Err(reason) => self.mark(reason),
        }
    }

    /// Notes that the command can end well when one of the calls from the one at `first` on fails.
    fn can_go_unseen(&mut self, first: usize) {
        for call in &mut self.calls[first..] {
            call.when_it_fails = WhenItFails::CanGoUnseen;
        }
    }

    /// Walks a list that runs in a shell of its own, or whose exit code nothing looks at. What it
    /// sets does not count after it.
    fn walk_apart(&mut self, list: &CompoundList, input: &CallInput, level: usize) {
        let (first, pipefail) = (self.calls.len(), self.pipefail);
        self.walk_list(list, input, level);
        self.can_go_unseen(first);
        self.pipefail = pipefail;
    }

    /// Walks a part of a loop like a list that [`Self::walk_apart`] walks.
    fn walk_repeated(&mut self, list: &CompoundList, input: &CallInput, level: usize) {
        let first = self.calls.len();
        self.walk_apart(list, input, level);
        for call in &mut self.calls[first..] {
            call.is_repeated = true;
        }
    }

    /// Notes that the errors of the calls from the one at `first` on go to a file, when one of the
    /// `redirects` says so.
    fn note_lost_errors<'a>(
        &mut self,
        first: usize,
        redirects: impl IntoIterator<Item = &'a IoRedirect>,
    ) {
        if redirects.into_iter().any(sends_errors_to_a_file) {
            for call in &mut self.calls[first..] {
                call.may_hide_its_failure = true;
            }
        }
    }

    /// Walks `text` like a list that [`Self::walk_apart`] walks.
    fn walk_text_apart(&mut self, text: &str, level: usize) {
        let (first, pipefail) = (self.calls.len(), self.pipefail);
        self.walk_with_pipes_apart(|walker| walker.walk_text(text, level));
        self.can_go_unseen(first);
        self.pipefail = pipefail;
    }

    fn walk_process_substitution(&mut self, list: &CompoundList, level: usize) {
        self.walk_with_pipes_apart(|walker| {
            walker.in_own_shell(|walk| walk.walk_apart(list, &CallInput::Inherited, level));
        });
    }

    /// Calls `walk` for a substitution. Its exit code counts at most in `log=$(make | tail)`, so its
    /// pipes say nothing of those around it.
    fn walk_with_pipes_apart(&mut self, walk: impl FnOnce(&mut Self)) {
        let around = std::mem::take(&mut self.pipes);
        walk(self);
        let inside = std::mem::replace(&mut self.pipes, around);
        self.pipes.some_pass_on |= inside.some_pass_on && !inside.some_do_more;
    }

    fn walk_list(&mut self, list: &CompoundList, input: &CallInput, level: usize) {
        let mut newest = self.calls.len();
        for CompoundListItem(and_or, separator) in &list.0 {
            self.can_go_unseen(newest);
            newest = self.calls.len();
            match separator {
                SeparatorOperator::Async => {
                    self.in_own_shell(|walk| walk.walk_and_or(and_or, input, level));
                    self.can_go_unseen(newest);
                }
                SeparatorOperator::Sequence => self.walk_and_or(and_or, input, level),
            }
        }
    }

    fn walk_and_or(&mut self, list: &AndOrList, input: &CallInput, level: usize) {
        let mut after_the_last_or = self.calls.len();
        let mut surely_pipefail = None;
        for (operator, pipeline) in list {
            if matches!(operator, PipelineOperator::Or) {
                self.can_leave_parts_out = true;
                let next = self.calls.len();
                for call in &mut self.calls[after_the_last_or..] {
                    if call.when_it_fails == WhenItFails::CommandFails {
                        call.when_it_fails = WhenItFails::AnotherRuns(next);
                    }
                }
                after_the_last_or = next;
                self.pipefail &= surely_pipefail.unwrap_or(true);
            }
            self.walk_pipeline(pipeline, input, level);
            // Only the first part of the list is sure to run.
            surely_pipefail.get_or_insert(self.pipefail);
        }
        self.pipefail &= surely_pipefail.unwrap_or(true);
    }

    fn walk_pipeline(&mut self, pipeline: &Pipeline, input: &CallInput, level: usize) {
        let (first, pipefail) = (self.calls.len(), self.pipefail);
        let mut parts = Vec::new();
        for (index, command) in pipeline.seq.iter().enumerate() {
            let input = if index == 0 { input } else { &CallInput::Pipe };
            parts.push(self.calls.len());
            if pipeline.seq.len() == 1 {
                self.walk_part(command, input, level);
            } else {
                self.in_own_shell(|walk| walk.walk_part(command, input, level));
            }
        }
        self.note_the_pipe(&parts, pipefail);
        if parts.len() > 1 {
            if !pipefail {
                self.note_the_readers(pipeline, &parts);
            }
            // Each part ran in a shell of its own.
            self.pipefail = pipefail;
        }
        if pipeline.bang {
            self.can_go_unseen(first);
        }
    }

    /// Notes on the calls of a pipe what its later parts do with their output and their exit codes.
    /// `parts` holds where the calls of each part start. It goes through them once, from the end, since
    /// a pipe can be as long as the longest command.
    fn note_the_pipe(&mut self, parts: &[usize], pipefail: bool) {
        let mut end_of_part = self.calls.len();
        let mut end_is_cut = false;
        for (after, start) in parts.iter().rev().enumerate() {
            let calls = &mut self.calls[*start..end_of_part];
            let keeps_the_end =
                |call: &Call| PROGRAMS_THAT_KEEP_THE_END.contains(&started_program(call));
            let cuts_the_end = calls.is_empty() || !calls.iter().all(keeps_the_end);
            if after > 0 {
                for call in calls {
                    call.may_hide_its_failure |= end_is_cut;
                    if !pipefail {
                        call.exit_code_is_dropped = true;
                        call.when_it_fails = WhenItFails::CanGoUnseen;
                    }
                }
            }
            end_is_cut |= cuts_the_end;
            end_of_part = *start;
        }
    }

    /// Notes what reads from the pipe of `pipeline`, whose parts have their calls from `parts` on.
    fn note_the_readers(&mut self, pipeline: &Pipeline, parts: &[usize]) {
        let ends = parts[1..].iter().copied().chain([self.calls.len()]);
        let mut calls = parts.iter().zip(ends).map(|(start, end)| *start..end);
        let first = calls.next().unwrap_or_default();
        let mut last_reader = "";
        for (command, calls) in pipeline.seq[1..].iter().zip(calls) {
            let calls = &self.calls[calls];
            // Those before the last call of a simple command are in its substitutions.
            let readers = match command {
                Command::Simple(_) => &calls[calls.len().saturating_sub(1)..],
                Command::Compound(..) | Command::Function(_) => calls,
            };
            let passes_on =
                |call: &Call| PROGRAMS_THAT_KEEP_THE_END.contains(&started_program(call));
            if readers.is_empty() || !readers.iter().all(passes_on) {
                self.pipes.some_do_more = true;
                return;
            }
            last_reader = readers.last().map_or("", started_program);
        }
        self.pipes.some_pass_on = true;
        if !self.calls[first].iter().all(only_shows) {
            self.pipes.hides_a_failure = Some(last_reader.to_owned());
        }
    }

    fn walk_part(&mut self, command: &Command, input: &CallInput, level: usize) {
        match command {
            Command::Simple(simple) => self.walk_simple(simple, input, level),
            Command::Compound(compound, redirects) => {
                let mut input = input.clone();
                for redirect in redirects.iter().flat_map(|list| &list.0) {
                    self.walk_redirect(redirect, &mut input, level);
                }
                let first = self.calls.len();
                self.walk_compound(compound, &input, level);
                self.note_lost_errors(first, redirects.iter().flat_map(|list| &list.0));
            }
            Command::Function(function) => {
                let mut input = input.clone();
                for redirect in function.body.1.iter().flat_map(|list| &list.0) {
                    self.walk_redirect(redirect, &mut input, level);
                }
                let (first, pipefail) = (self.calls.len(), self.pipefail);
                self.functions.push(function.fname.value.clone());
                self.walk_compound(&function.body.0, &input, level);
                self.can_go_unseen(first);
                for call in &mut self.calls[first..] {
                    call.is_repeated = true;
                }
                self.pipefail = pipefail;
            }
        }
    }

    fn walk_compound(&mut self, compound: &CompoundCommand, input: &CallInput, level: usize) {
        let pipefail = self.pipefail;
        self.can_leave_parts_out |= !matches!(
            compound,
            CompoundCommand::BraceGroup(_) | CompoundCommand::Subshell(_)
        );
        match compound {
            CompoundCommand::Arithmetic(arithmetic) => {
                self.walk_expanding_text(&arithmetic.expr.value, level);
            }
            CompoundCommand::ArithmeticForClause(clause) => {
                for expression in [&clause.initializer, &clause.condition, &clause.updater]
                    .into_iter()
                    .flatten()
                {
                    self.walk_expanding_text(&expression.value, level);
                }
                self.walk_repeated(&clause.body.list, input, level);
            }
            CompoundCommand::BraceGroup(group) => self.walk_list(&group.list, input, level),
            CompoundCommand::Subshell(subshell) => {
                self.in_own_shell(|walk| walk.walk_list(&subshell.list, input, level));
            }
            CompoundCommand::ForClause(clause) => {
                for value in clause.values.iter().flatten() {
                    self.read(&value.value, level);
                }
                self.walk_repeated(&clause.body.list, input, level);
            }
            CompoundCommand::CaseClause(clause) => {
                self.read(&clause.value.value, level);
                for case in &clause.cases {
                    for pattern in &case.patterns {
                        self.read(&pattern.value, level);
                    }
                    if let Some(list) = &case.cmd {
                        self.walk_list(list, input, level);
                    }
                }
            }
            CompoundCommand::IfClause(clause) => {
                self.walk_apart(&clause.condition, input, level);
                self.walk_list(&clause.then, input, level);
                for other in clause.elses.iter().flatten() {
                    if let Some(condition) = &other.condition {
                        self.walk_apart(condition, input, level);
                    }
                    self.walk_list(&other.body, input, level);
                }
            }
            CompoundCommand::WhileClause(clause) | CompoundCommand::UntilClause(clause) => {
                self.walk_repeated(&clause.0, input, level);
                self.walk_repeated(&clause.1.list, input, level);
            }
            CompoundCommand::Coprocess(coprocess) => {
                let first = self.calls.len();
                self.in_own_shell(|walk| walk.walk_part(&coprocess.body, input, level));
                self.can_go_unseen(first);
            }
            CompoundCommand::ExtendedTest(test) => self.walk_test(&test.expr, level),
        }
        // What a subshell sets ends with it, and what a branch sets may never have been set.
        if !matches!(compound, CompoundCommand::BraceGroup(_)) {
            self.pipefail = pipefail;
        }
    }

    fn walk_test(&mut self, expression: &ExtendedTestExpr, level: usize) {
        match expression {
            ExtendedTestExpr::And(left, right) | ExtendedTestExpr::Or(left, right) => {
                self.walk_test(left, level);
                self.walk_test(right, level);
            }
            ExtendedTestExpr::Not(inner) | ExtendedTestExpr::Parenthesized(inner) => {
                self.walk_test(inner, level);
            }
            ExtendedTestExpr::UnaryTest(_, word) => {
                self.read(&word.value, level);
            }
            ExtendedTestExpr::BinaryTest(_, left, right) => {
                self.read(&left.value, level);
                self.read(&right.value, level);
            }
        }
    }

    fn walk_simple(&mut self, simple: &SimpleCommand, input: &CallInput, level: usize) {
        let mut input = input.clone();
        let mut assignments = Vec::new();
        for item in simple.prefix.iter().flat_map(|prefix| &prefix.0) {
            match item {
                CommandPrefixOrSuffixItem::AssignmentWord(assignment, _) => {
                    let value = self.read_assignment(assignment, level);
                    assignments.push((assignment_name(assignment), value));
                }
                other => self.walk_item(other, &mut input, level),
            }
        }
        let Some(name) = &simple.word_or_name else {
            self.set_variables.extend(assignments);
            return;
        };
        let mut words = vec![self.read(&name.value, level)];
        let mut plain_words = Vec::new();
        let mut wildcard_starts = Vec::new();
        for item in simple.suffix.iter().flat_map(|suffix| &suffix.0) {
            match item {
                CommandPrefixOrSuffixItem::Word(word) => {
                    let read = self.read(&word.value, level);
                    plain_words.push((word.value.as_str(), read.clone()));
                    words.push(read);
                    wildcard_starts.extend(wildcard_start(&word.value));
                }
                CommandPrefixOrSuffixItem::AssignmentWord(assignment, word) => {
                    // `export PGHOST=db` sets the variable for what follows.
                    let value = self.read_assignment(assignment, level);
                    self.set_variables
                        .push((assignment_name(assignment), value));
                    words.push(self.read(&word.value, level));
                }
                other => self.walk_item(other, &mut input, level),
            }
        }
        if sets_variables(&words) {
            for (raw, read) in plain_words {
                self.set_from_word(raw, read.as_deref());
            }
        }
        let first = self.calls.len();
        self.add_call(words, wildcard_starts, assignments, input, level);
        let prefix = simple.prefix.iter().flat_map(|prefix| &prefix.0);
        let suffix = simple.suffix.iter().flat_map(|suffix| &suffix.0);
        self.note_lost_errors(
            first,
            prefix.chain(suffix).filter_map(|item| match item {
                CommandPrefixOrSuffixItem::IoRedirect(redirect) => Some(redirect),
                _ => None,
            }),
        );
    }

    /// Sets the variable in a word such as `"NAME=value"`, whose quotes keep the parser from taking it
    /// for an assignment.
    fn set_from_word(&mut self, raw: &str, read: Option<&str>) {
        let unquoted = raw.replace(['"', '\'', '\\'], "");
        let (name, value) = match read.unwrap_or(&unquoted).split_once('=') {
            // `NAME+=more` adds to a value that is not known here.
            Some((name, _)) if name.ends_with('+') => (name.trim_end_matches('+'), None),
            Some((name, value)) => (name, read.is_some().then(|| value.to_owned())),
            None => ("", None),
        };
        if is_variable_name(name) {
            self.set_variables.push((name.to_owned(), value));
        } else if read.is_none() {
            self.sets_a_built_name = true;
        }
    }

    fn add_call(
        &mut self,
        words: Vec<Word>,
        wildcard_starts: Vec<String>,
        mut assignments: Vec<(String, Word)>,
        input: CallInput,
        level: usize,
    ) {
        let found = look_through(words);
        let words = match found.runs {
            Runs::Command {
                words,
                assignments: set,
            } => {
                assignments.extend(set);
                words
            }
            Runs::Nothing => Vec::new(),
            Runs::Unreadable(reason) => {
                self.mark(reason);
                Vec::new()
            }
        };
        let program = words
            .first()
            .and_then(|name| name.as_deref())
            .map(program_name);
        // `eval` runs text it builds, and `source` and `.` run a file's text. What `eval` is
        // given in plain words is walked too, and still counts as built, since bash reads it at
        // run time.
        if matches!(program, Some("eval" | "source" | ".")) {
            self.mark(UnreadableReason::RunsBuiltText);
        }
        let first = self.calls.len();
        if program == Some("eval") {
            let written: Option<Vec<&str>> = words[1..].iter().map(Option::as_deref).collect();
            if let Some(written) = written {
                self.walk_text(&written.join(" "), level + 1);
            }
        }
        if program == Some("set") {
            self.pipefail = sets_pipefail(&words).unwrap_or(self.pipefail);
        }
        if program == Some("trap") {
            self.walk_trap(&words, level);
        }
        match shell_script(&words, &input) {
            Some(ShellScript::Written(script)) => {
                let outside = self.pipefail;
                self.pipefail = sets_pipefail(&words) == Some(true);
                let own = std::mem::take(&mut self.pipes);
                self.in_own_shell(|walk| walk.walk_text(&script, level + 1));
                let other = std::mem::replace(&mut self.pipes, own);
                let hides = other.hides_a_failure.or(other.hides_one_in_another_shell);
                if hides.is_some() {
                    self.pipes.hides_one_in_another_shell = hides;
                }
                self.pipefail = outside;
            }
            Some(ShellScript::Built) => self.mark(UnreadableReason::RunsBuiltText),
            Some(ShellScript::None) | None => {}
        }
        if self.calls.len() > first && !assignments.is_empty() {
            self.pass_on(first, &[Arc::new(assignments.clone())]);
        }
        self.calls.push(Call {
            words,
            wrapped: found.wrapped,
            wildcard_starts,
            assignments,
            passed_on: Vec::new(),
            input,
            shells: self.shells.clone(),
            exit_code_is_dropped: false,
            may_hide_its_failure: false,
            is_repeated: false,
            when_it_fails: WhenItFails::CommandFails,
        });
    }

    /// `trap 'TEXT' SIGNAL...` runs TEXT later, as a command of its own.
    fn walk_trap(&mut self, words: &[Word], level: usize) {
        let mut arguments = &words[1..];
        let after_double_dash = arguments.first().and_then(Option::as_deref) == Some("--");
        if after_double_dash {
            arguments = &arguments[1..];
        }
        let [action, _signal, ..] = arguments else {
            return;
        };
        // `-` resets the signals and an empty text ignores them. Before `--` any other leading
        // `-` is an option, which bash refuses; after it the text runs.
        match action.as_deref() {
            Some("" | "-") => {}
            Some(text) if text.starts_with('-') && !after_double_dash => {}
            Some(text) => self.walk_text_apart(text, level + 1),
            None => self.mark(UnreadableReason::RunsBuiltText),
        }
    }

    fn walk_item(&mut self, item: &CommandPrefixOrSuffixItem, input: &mut CallInput, level: usize) {
        match item {
            CommandPrefixOrSuffixItem::IoRedirect(redirect) => {
                self.walk_redirect(redirect, input, level);
            }
            CommandPrefixOrSuffixItem::ProcessSubstitution(_, subshell) => {
                self.walk_process_substitution(&subshell.list, level);
            }
            CommandPrefixOrSuffixItem::Word(word)
            | CommandPrefixOrSuffixItem::AssignmentWord(_, word) => {
                self.read(&word.value, level);
            }
        }
    }

    fn walk_redirect(&mut self, redirect: &IoRedirect, input: &mut CallInput, level: usize) {
        match redirect {
            IoRedirect::File(fd, kind, target) => {
                let reads_input = fd.is_none_or(|fd| fd == 0)
                    && matches!(
                        kind,
                        IoFileRedirectKind::Read | IoFileRedirectKind::ReadAndWrite
                    );
                match target {
                    IoFileRedirectTarget::Filename(word)
                    | IoFileRedirectTarget::Duplicate(word) => {
                        let file = self.read(&word.value, level);
                        let only_reads = matches!(
                            kind,
                            IoFileRedirectKind::Read | IoFileRedirectKind::DuplicateInput
                        );
                        self.written_to.extend(file.filter(|_| !only_reads));
                    }
                    IoFileRedirectTarget::ProcessSubstitution(_, subshell) => {
                        self.walk_process_substitution(&subshell.list, level);
                    }
                    IoFileRedirectTarget::Fd(_) => {}
                }
                if reads_input {
                    *input = CallInput::File;
                }
            }
            IoRedirect::HereDocument(fd, document) => {
                let text = if document.requires_expansion {
                    self.read_expanding(&document.doc.value, level)
                } else {
                    Some(document.doc.value.clone())
                };
                if fd.is_none_or(|fd| fd == 0) {
                    *input = CallInput::Text(text);
                }
            }
            IoRedirect::HereString(fd, word) => {
                let text = self.read(&word.value, level).map(|text| text + "\n");
                if fd.is_none_or(|fd| fd == 0) {
                    *input = CallInput::Text(text);
                }
            }
            IoRedirect::OutputAndError(word, _) => {
                let file = self.read(&word.value, level);
                self.written_to.extend(file);
            }
        }
    }

    fn read_assignment(&mut self, assignment: &Assignment, level: usize) -> Word {
        match &assignment.value {
            AssignmentValue::Scalar(word) => {
                let value = self.read(&word.value, level);
                // `NAME+=more` adds to a value that is not known here.
                value.filter(|_| !assignment.append)
            }
            AssignmentValue::Array(elements) => {
                for (key, value) in elements {
                    if let Some(key) = key {
                        self.read(&key.value, level);
                    }
                    self.read(&value.value, level);
                }
                None
            }
        }
    }

    /// Reads a word, walks the commands its substitutions run, and returns its text.
    fn read(&mut self, raw: &str, level: usize) -> Word {
        let Ok(word) = read_word(raw) else {
            self.mark(UnreadableReason::DoesNotParse);
            return None;
        };
        for command in &word.commands {
            self.in_own_shell(|walk| walk.walk_text_apart(command, level + 1));
        }
        word.text
    }

    fn read_expanding(&mut self, raw: &str, level: usize) -> Word {
        let Ok(text) = read_expanding_text(raw) else {
            self.mark(UnreadableReason::DoesNotParse);
            return None;
        };
        for command in &text.commands {
            self.in_own_shell(|walk| walk.walk_text_apart(command, level + 1));
        }
        text.text
    }

    fn walk_expanding_text(&mut self, raw: &str, level: usize) {
        self.read_expanding(raw, level);
    }
}

fn sends_errors_to_a_file(redirect: &IoRedirect) -> bool {
    matches!(
        redirect,
        IoRedirect::File(
            Some(2),
            IoFileRedirectKind::Write | IoFileRedirectKind::Append | IoFileRedirectKind::Clobber,
            IoFileRedirectTarget::Filename(_),
        )
    )
}

/// Whether the options of `set` or of a shell turn `pipefail` on or off, or none when they do neither.
fn sets_pipefail(words: &[Word]) -> Option<bool> {
    words.windows(2).rev().find_map(|pair| match pair {
        [Some(option), Some(name)] if name == "pipefail" && option.ends_with('o') => {
            Some(option.starts_with('-'))
        }
        _ => None,
    })
}

/// What stands before the wildcard in a word such as `build/*`, when bash builds nothing else of it.
fn wildcard_start(raw: &str) -> Option<String> {
    read_word(raw.strip_suffix('*')?).ok()?.text
}

/// Whether these words run a bash command that sets variables, also behind `builtin` and `command`.
fn sets_variables(words: &[Word]) -> bool {
    let command = words.iter().map(Option::as_deref).find(|word| {
        word.is_none_or(|word| !["builtin", "command"].contains(&word) && !word.starts_with('-'))
    });
    matches!(command, Some(Some(name)) if SET_VARIABLES.contains(&name))
}

fn is_variable_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .chars()
            .all(|letter| letter == '_' || letter.is_ascii_alphanumeric())
}

fn assignment_name(assignment: &Assignment) -> String {
    match &assignment.name {
        brush_parser::ast::AssignmentName::VariableName(name)
        | brush_parser::ast::AssignmentName::ArrayElementName(name, _) => name.clone(),
    }
}

/// Parses one piece of command text, after the checks that keep the parser's stack bounded.
pub(crate) fn parse(text: &str) -> Result<Program, UnreadableReason> {
    if text.len() > LONGEST_COMMAND {
        return Err(UnreadableReason::TooLong);
    }
    let options = ParserOptions::default();
    let tokens = brush_parser::tokenize_str_with_options(text, &options.tokenizer_options())
        .map_err(|_| UnreadableReason::DoesNotParse)?;
    if tokens.iter().filter(|token| opens_block(token)).count() > MOST_OPENING_TOKENS {
        return Err(UnreadableReason::TooDeep);
    }
    Parser::new(text.as_bytes(), &options)
        .parse_program()
        .map_err(|_| UnreadableReason::DoesNotParse)
}

fn opens_block(token: &Token) -> bool {
    match token {
        Token::Operator(operator, _) => operator.starts_with('('),
        Token::Word(word, _) => matches!(
            word.as_str(),
            "{" | "if"
                | "while"
                | "until"
                | "for"
                | "case"
                | "select"
                | "coproc"
                | "[["
                | "function"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn programs(command: &str) -> Vec<Vec<String>> {
        let walk = walk_command(command);
        assert_eq!(walk.unreadable, [], "{command}");
        walk.calls
            .into_iter()
            .map(|call| {
                call.words
                    .into_iter()
                    .map(Option::unwrap_or_default)
                    .collect()
            })
            .collect()
    }

    #[test]
    fn what_runs_after_a_failure_is_known_where_git_starts_programs_in_between() {
        let walk = walk_command("git -c core.pager=p log && a || c");
        let programs = |calls: &[Call]| -> Vec<Word> {
            calls.iter().map(|call| call.words[0].clone()).collect()
        };
        assert_eq!(
            programs(&walk.calls),
            ["git", "p", "a", "c"].map(|name| Some(name.to_owned()))
        );
        assert_eq!(walk.calls[0].when_it_fails, WhenItFails::AnotherRuns(3));
        assert_eq!(walk.calls[2].when_it_fails, WhenItFails::AnotherRuns(3));
        // One that ran before has not moved.
        let walk = walk_command("a || git -c core.pager=p log");
        assert_eq!(walk.calls[0].when_it_fails, WhenItFails::AnotherRuns(1));
    }

    #[test]
    fn every_part_of_a_command_is_visited() {
        let found = programs(
            "a 1 | b && (c; { d; }) || e $(f) \"`g`\" <(h) > >(i) && for x in $(j); do k; done; \
             if l; then m; elif n; then o; else p; fi; while q; do r; done; \
             case $(s) in t) u;; esac; v() { w; }; [[ $(x) == y ]]; (( $(z) ))",
        );
        let names: Vec<&str> = found.iter().map(|call| call[0].as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            [
                "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p",
                "q", "r", "s", "u", "w", "x", "z"
            ],
            "{names:?}"
        );
    }

    #[test]
    fn scripts_written_for_a_shell_are_read_again() {
        assert_eq!(
            programs("bash -c 'terraform destroy'"),
            [
                vec!["terraform", "destroy"],
                vec!["bash", "-c", "terraform destroy"]
            ]
        );
        let found = programs("sh <<'EOF'\nkubectl delete ns a\nEOF\n");
        assert_eq!(found[0], ["kubectl", "delete", "ns", "a"]);
        let found = programs("bash <<EOF\nkubectl delete ns \\$x\nEOF\n");
        assert_eq!(found[0], ["kubectl", "delete", "ns", ""]);
        let found = programs("bash <<< 'git push -f'");
        assert_eq!(found[0], ["git", "push", "-f"]);
    }

    #[test]
    fn substitutions_in_a_here_document_run_even_for_other_programs() {
        let found = programs("cat <<EOF\n$(terraform destroy)\nEOF\n");
        assert_eq!(found[0], ["terraform", "destroy"]);
        let found = programs("cat <<'EOF'\n$(terraform destroy)\nEOF\n");
        assert_eq!(found, [vec!["cat"]]);
    }

    #[test]
    fn variables_are_kept_for_the_call_or_for_the_rest_of_the_command() {
        let walk = walk_command("PGHOST=db psql; export DATABASE_URL=x; A=1");
        assert_eq!(
            walk.calls[0].assignments,
            [("PGHOST".to_owned(), Some("db".to_owned()))]
        );
        assert_eq!(
            walk.set_variables,
            [
                ("DATABASE_URL".to_owned(), Some("x".to_owned())),
                ("A".to_owned(), Some("1".to_owned()))
            ]
        );
    }

    #[test]
    fn a_pipe_or_a_file_is_the_input_of_a_call() {
        let walk = walk_command("a | b < f; c <<< x");
        assert_eq!(walk.calls[0].input, CallInput::Inherited);
        assert_eq!(walk.calls[1].input, CallInput::File);
        assert_eq!(walk.calls[2].input, CallInput::Text(Some("x\n".to_owned())));
    }

    #[test]
    fn only_a_redirect_of_descriptor_0_changes_the_input() {
        let inputs = |command: &str| -> Vec<CallInput> {
            walk_command(command)
                .calls
                .into_iter()
                .map(|call| call.input)
                .collect()
        };
        assert_eq!(
            inputs("a 0< f; b <> f; c > f; d 3< f; e 2> f"),
            [
                CallInput::File,
                CallInput::File,
                CallInput::Inherited,
                CallInput::Inherited,
                CallInput::Inherited
            ]
        );
        assert_eq!(
            inputs("a 0<<< x; b 3<<< x; c 0<<EOF\nx\nEOF\nd 3<<EOF\nx\nEOF\n"),
            [
                CallInput::Text(Some("x\n".to_owned())),
                CallInput::Inherited,
                CallInput::Text(Some("x\n".to_owned())),
                CallInput::Inherited
            ]
        );
    }

    fn reasons(command: &str) -> Vec<UnreadableReason> {
        walk_command(command).unreadable
    }

    #[test]
    fn plain_words_given_to_eval_are_walked_and_still_count_as_built() {
        for command in ["eval \"terraform destroy\"", "eval terraform destroy"] {
            let walk = walk_command(command);
            let destroy: Vec<Word> = ["terraform", "destroy"]
                .map(|word| Some(word.to_owned()))
                .to_vec();
            assert!(walk.calls.iter().any(|call| call.words == destroy));
            assert_eq!(walk.unreadable, [UnreadableReason::RunsBuiltText]);
        }
        let deep = "eval ".repeat(DEEPEST_LEVEL + 1) + "ls";
        assert!(reasons(&deep).contains(&UnreadableReason::TooDeep));
    }

    #[test]
    fn each_form_the_gate_cant_read_says_why() {
        assert_eq!(reasons("echo 'x"), [UnreadableReason::DoesNotParse]);
        assert_eq!(reasons("if x; then"), [UnreadableReason::DoesNotParse]);
        let longest = format!("echo {}", "a".repeat(LONGEST_COMMAND - 5));
        assert_eq!(reasons(&longest), []);
        let long = format!("{longest}a");
        assert_eq!(reasons(&long), [UnreadableReason::TooLong]);
        assert_eq!(reasons("$cmd destroy"), [UnreadableReason::WordNotLiteral]);
        assert_eq!(reasons("sudo $cmd"), [UnreadableReason::WordNotLiteral]);
        assert_eq!(reasons("eval \"$x\""), [UnreadableReason::RunsBuiltText]);
        assert_eq!(reasons("curl x | sh"), [UnreadableReason::RunsBuiltText]);
        assert_eq!(reasons("bash < x.sh"), [UnreadableReason::RunsBuiltText]);
        assert_eq!(reasons("bash -c \"$x\""), [UnreadableReason::RunsBuiltText]);
        assert_eq!(reasons("bash run.sh"), [UnreadableReason::RunsBuiltText]);
        assert_eq!(
            reasons(". ./teardown.sh"),
            [UnreadableReason::RunsBuiltText]
        );
        assert_eq!(
            reasons("source <(echo terraform destroy)"),
            [UnreadableReason::RunsBuiltText]
        );
    }

    #[test]
    fn nesting_past_the_deepest_level_is_too_deep() {
        let mut command = "terraform destroy".to_owned();
        for _ in 0..DEEPEST_LEVEL {
            command = format!("echo $({command})");
        }
        assert_eq!(reasons(&command), []);
        let deeper = format!("echo $({command})");
        assert_eq!(reasons(&deeper), [UnreadableReason::TooDeep]);
        // A substitution in a here-document is a level too.
        let mut inner = "terraform destroy".to_owned();
        for _ in 1..DEEPEST_LEVEL {
            inner = format!("echo $({inner})");
        }
        let in_document = format!("cat <<EOF\n$({inner})\nEOF\n");
        assert_eq!(reasons(&in_document), []);
        let deeper_in_document = format!("cat <<EOF\n$(echo $({inner}))\nEOF\n");
        assert_eq!(reasons(&deeper_in_document), [UnreadableReason::TooDeep]);
        let mut command = "terraform destroy".to_owned();
        for _ in 0..=DEEPEST_LEVEL {
            command = format!("bash -c {}", shell_quote(&command));
        }
        assert_eq!(reasons(&command), [UnreadableReason::TooDeep]);
    }

    fn shell_quote(text: &str) -> String {
        format!("'{}'", text.replace('\'', "'\\''"))
    }

    #[test]
    fn the_text_of_a_trap_is_walked_a_level_deeper_unless_it_is_an_option() {
        assert_eq!(
            programs("trap -- '-x now' EXIT"),
            [vec!["-x", "now"], vec!["trap", "--", "-x now", "EXIT"]]
        );
        assert_eq!(
            programs("trap '-x now' EXIT"),
            [vec!["trap", "-x now", "EXIT"]]
        );
        let mut command = "ls".to_owned();
        for _ in 1..DEEPEST_LEVEL {
            command = format!("echo $({command})");
        }
        assert_eq!(reasons(&format!("trap '{command}' EXIT")), []);
        let deeper = format!("trap 'echo $({command})' EXIT");
        assert_eq!(reasons(&deeper), [UnreadableReason::TooDeep]);
    }

    #[test]
    fn a_thousand_nested_blocks_end_as_too_deep_without_a_crash() {
        for (open, close) in [("( ", " )"), ("{ ", "; }"), ("if a; then ", "; fi")] {
            let command = format!("{}b{}", open.repeat(1000), close.repeat(1000));
            assert_eq!(reasons(&command), [UnreadableReason::TooDeep], "{open}");
        }
        let command = format!("echo {}x{}", "\"$(echo ".repeat(1000), ")\"".repeat(1000));
        assert_ne!(reasons(&command), []);
    }

    #[test]
    fn nested_blocks_up_to_the_bound_are_read() {
        let depth = MOST_OPENING_TOKENS;
        for (open, close) in [("( ", " )"), ("{ ", "; }"), ("if a; then ", "; fi")] {
            let command = format!("{}b{}", open.repeat(depth), close.repeat(depth));
            assert_eq!(reasons(&command), [], "{open}");
        }
    }
}
