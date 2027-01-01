//! Names a command as short as a person still knows it by.

use crate::bare_command::bare_command;
use crate::command_walk::walk_command;
use crate::project_runner::started_program;
use crate::script_file::runs_lines_of_the_command;

/// `command` without the step into the folder `workspace` in front of it, where it runs anyway, and
/// without what shortens its output after it. A script of several lines that is written into the
/// command has the name of its program and its length instead, as in `python3 script, 59 lines`.
#[must_use]
pub fn command_label(command: &str, workspace: &str) -> String {
    let bare = bare_command(command, workspace);
    if let Some(program) = program_of_script(bare) {
        return format!("{program} script, {} lines", command.trim().lines().count());
    }
    let has_words = !bare.is_empty();
    let label = if has_words { bare } else { command.trim() };
    label.to_owned()
}

/// The program that runs the script of several lines in `command`, or none when the command does
/// anything else too.
fn program_of_script(command: &str) -> Option<String> {
    command.lines().nth(1)?;
    let walk = walk_command(command);
    let [call] = walk.calls.as_slice() else {
        return None;
    };
    runs_lines_of_the_command(call).then(|| started_program(call).to_owned())
}

#[cfg(test)]
mod tests {
    use super::command_label;

    #[test]
    fn a_label_leaves_out_the_step_into_the_project_and_the_cut_of_the_output() {
        for (command, label) in [
            ("cd /work/dates && pytest -q 2>&1 | tail -20", "pytest -q"),
            ("cd /work/other && make", "cd /work/other && make"),
            ("  make all\n", "make all"),
            ("make \\\n  all", "make \\\n  all"),
            ("cd /work/dates && | tail", "cd /work/dates && | tail"),
            ("", ""),
        ] {
            assert_eq!(command_label(command, "/work/dates"), label, "{command:?}");
        }
    }

    #[test]
    fn a_script_in_the_command_is_named_by_its_program_and_its_length() {
        let script = "from pathlib import Path\nprint(Path.cwd())\n";
        for (command, label) in [
            (
                format!("cd /work/dates && python3 - <<'EOF'\n{script}EOF"),
                "python3 script, 4 lines",
            ),
            (
                format!("timeout 60 /usr/bin/python3 <<EOF\n{script}$HOME\nEOF\n"),
                "python3 script, 5 lines",
            ),
            (
                "node -e 'const a = 1;\nconsole.log(a);'".to_owned(),
                "node script, 2 lines",
            ),
            (
                format!("bash -s -- --all <<'EOF'\n{script}EOF"),
                "bash script, 4 lines",
            ),
            (
                format!("python3 -u -W ignore <<'EOF'\n{script}EOF"),
                "python3 script, 4 lines",
            ),
        ] {
            assert_eq!(command_label(&command, "/work/dates"), label);
        }
    }

    #[test]
    fn a_command_that_does_more_than_run_a_script_keeps_its_words() {
        for command in [
            "python3 - <<'EOF'\nprint(1)\nEOF\npytest -q",
            "cat > notes.txt <<'EOF'\none\ntwo\nEOF",
            "python3 tool.py \\\n  --all",
            "python3 -c 'print(1)'",
            "bash deploy.sh <<'EOF'\nyes\nEOF",
            "python3 manage.py shell <<'EOF'\nprint(1)\nEOF",
            "python3 tools/commit.py -m 'first\nsecond'",
            "python3 -m code <<'EOF'\nprint(1)\nEOF",
            "python3 -um code <<'EOF'\nprint(1)\nEOF",
            "python3 - \\\n  --all",
        ] {
            assert_eq!(command_label(command, "/work/dates"), command);
        }
    }
}
