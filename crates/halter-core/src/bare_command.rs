//! Finds the part of a command that says what it runs.

/// Programs that pass on a part of what they read, and nothing else.
const PROGRAMS_THAT_CUT: [&str; 3] = ["cat", "head", "tail"];

/// `command` without the step into the folder `workspace` in front of it, where it runs anyway, and
/// without what shortens its output after it, as `2>&1 | tail -20` does.
///
/// Two commands with the same such part run the same thing, whatever they show of it.
pub(crate) fn bare_command<'a>(command: &'a str, workspace: &str) -> &'a str {
    let mut bare = command.trim();
    while let Some(after) = after_the_step(bare, workspace) {
        bare = after.trim_start();
    }
    while let Some(before) = before_the_cut(bare) {
        bare = before.trim_end();
    }
    bare.strip_suffix("2>&1").unwrap_or(bare).trim_end()
}

/// What stands after a `cd` to `workspace` at the start of `command`, or none when there is no such
/// step.
fn after_the_step<'a>(command: &'a str, workspace: &str) -> Option<&'a str> {
    let folder = command.strip_prefix("cd ")?.trim_start();
    let (folder, after) = match folder.chars().next()? {
        quote @ ('"' | '\'') => folder[1..].split_once(quote)?,
        _ => folder.split_at(folder.find([' ', '\n', ';', '&'])?),
    };
    let is_workspace = folder == "." || folder.strip_suffix('/').unwrap_or(folder) == workspace;
    let after = after.trim_start_matches(' ');
    let mut ends = ["&&", ";", "\n"].iter();
    ends.find_map(|end| after.strip_prefix(end))
        .filter(|_| is_workspace)
}

/// What stands before the last pipe of `command` when the program after it only cuts the output, or
/// none.
fn before_the_cut(command: &str) -> Option<&str> {
    let (before, last) = command.rsplit_once('|')?;
    let mut words = last.split_ascii_whitespace();
    let cuts = PROGRAMS_THAT_CUT.contains(&words.next()?);
    let is_count = |word: &str| {
        word.starts_with(|first: char| "-+".contains(first) || first.is_ascii_digit())
            && word[1..].bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    // `a || cat -n` runs `cat` in the place of what failed.
    (cuts && !before.ends_with('|') && words.all(is_count)).then_some(before)
}

#[cfg(test)]
mod tests {
    use super::bare_command;

    #[test]
    fn the_step_into_the_project_and_the_cut_of_the_output_are_left_out() {
        for command in [
            "pytest -q",
            "  pytest -q\n",
            "cd /work/dates && pytest -q",
            "cd /work/dates/ ; pytest -q",
            "cd /work/dates; pytest -q 2>&1",
            "cd '/work/dates' && pytest -q",
            "cd \"/work/dates\"\npytest -q",
            "cd . && cd /work/dates&&pytest -q 2>&1 | tail -20",
            "pytest -q | tail -n +5 | head -c 500",
            "pytest -q 2>&1 | cat",
        ] {
            assert_eq!(
                bare_command(command, "/work/dates"),
                "pytest -q",
                "{command}"
            );
        }
    }

    #[test]
    fn what_changes_what_runs_stays() {
        for command in [
            "cd /work/dates/src && pytest",
            "cd /work/dates-2 && pytest",
            "cd /work/dates",
            "cd /work/dates || pytest",
            "pytest || cat",
            "pytest | grep failed",
            "pytest | tail log.txt",
            "pytest | tail -5 > log.txt",
            "rg 'a | tail -5'",
            "pytest > log.txt",
            "pytest |",
        ] {
            assert_eq!(bare_command(command, "/work/dates"), command);
        }
    }
}
