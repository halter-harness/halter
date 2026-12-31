//! A call that starts a shell, and the script that shell runs.

use crate::wrapper_command::{Word, program_name};

/// Where a call's standard input comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CallInput {
    /// The input the whole command was given.
    Inherited,
    /// The output of the command before it in a pipe.
    Pipe,
    /// A file.
    File,
    /// A here-document or a here-string: its text, or `None` when bash builds it at run time.
    Text(Option<String>),
}

/// The script a shell runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShellScript {
    /// Text written into the command, which the gate reads again.
    Written(String),
    /// Text from a pipe, a file, a variable or a substitution, which the gate can't see.
    Built,
    /// No script: the shell only prints its version or help.
    None,
}

const SHELLS: [&str; 12] = [
    "sh", "bash", "dash", "zsh", "ksh", "mksh", "ash", "yash", "posh", "csh", "tcsh", "fish",
];

/// Whether the program `name`, without its folder, is a shell.
pub(crate) fn is_a_shell(name: &str) -> bool {
    SHELLS.contains(&name)
}

/// The script a call runs when its program is a shell, or `None` when it is not a shell.
pub(crate) fn shell_script(words: &[Word], input: &CallInput) -> Option<ShellScript> {
    let name = words.first()?.as_deref()?;
    if !is_a_shell(program_name(name)) {
        return None;
    }
    let mut command_string = false;
    let mut from_input = false;
    let mut index = 1;
    while let Some(word) = words.get(index) {
        let Some(word) = word.as_deref() else {
            return Some(ShellScript::Built);
        };
        match word {
            "--" | "-" => {
                index += 1;
                break;
            }
            "--version" | "--help" => return Some(ShellScript::None),
            // fish's long form of `-c`.
            "--command" => {
                command_string = true;
            }
            _ if word.starts_with("--command=") => {
                return Some(ShellScript::Written(word["--command=".len()..].to_owned()));
            }
            "--rcfile" | "--init-file" => index += 1,
            _ if word.starts_with("--") => {}
            _ if word.starts_with(['-', '+']) && word.len() > 1 => {
                let letters = &word[1..];
                command_string |= word.starts_with('-') && letters.contains('c');
                from_input |= word.starts_with('-') && letters.contains('s');
                // `-o pipefail` and `-O extglob` take the next word.
                if letters.ends_with(['o', 'O']) {
                    index += 1;
                }
            }
            _ => break,
        }
        index += 1;
    }
    Some(if command_string {
        match words.get(index) {
            Some(Some(script)) => ShellScript::Written(script.clone()),
            Some(None) | None => ShellScript::Built,
        }
    } else if from_input || index >= words.len() {
        match input {
            CallInput::Text(Some(text)) => ShellScript::Written(text.clone()),
            CallInput::Text(None) | CallInput::Inherited | CallInput::Pipe | CallInput::File => {
                ShellScript::Built
            }
        }
    } else {
        // A script file. What it holds is not in the command.
        ShellScript::Built
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(text: &str, input: &CallInput) -> Option<ShellScript> {
        let words: Vec<Word> = text.split(' ').map(|word| Some(word.to_owned())).collect();
        shell_script(&words, input)
    }

    fn written(text: &str) -> ShellScript {
        ShellScript::Written(text.to_owned())
    }

    #[test]
    fn a_command_string_is_the_script() {
        let input = CallInput::Inherited;
        assert_eq!(script("bash -c x", &input), Some(written("x")));
        assert_eq!(script("/bin/sh -ec x name arg", &input), Some(written("x")));
        assert_eq!(script("bash -lc x", &input), Some(written("x")));
        assert_eq!(script("bash -o pipefail -c x", &input), Some(written("x")));
        assert_eq!(script("zsh --norc -c x", &input), Some(written("x")));
        assert_eq!(script("bash -c", &input), Some(ShellScript::Built));
        assert_eq!(script("tcsh -c x", &input), Some(written("x")));
        assert_eq!(script("fish --command x", &input), Some(written("x")));
        assert_eq!(script("fish --command=x", &input), Some(written("x")));
        assert_eq!(script("echo -c x", &input), None);
    }

    #[test]
    fn a_shell_reading_its_input_runs_a_here_document_or_unseen_text() {
        let here = CallInput::Text(Some("x\n".to_owned()));
        assert_eq!(script("bash", &here), Some(written("x\n")));
        assert_eq!(script("bash -s arg", &here), Some(written("x\n")));
        assert_eq!(script("sh -", &here), Some(written("x\n")));
        for input in [
            CallInput::Pipe,
            CallInput::File,
            CallInput::Inherited,
            CallInput::Text(None),
        ] {
            assert_eq!(script("bash", &input), Some(ShellScript::Built));
        }
        assert_eq!(script("bash run.sh", &here), Some(ShellScript::Built));
        assert_eq!(script("bash --version", &here), Some(ShellScript::None));
    }
}
