//! A command with the credentials it was given read as known words, so that `-u "$EXAMPLE_TOKEN"`
//! hides nothing from the gate.

use crate::command_walk::{Call, Walk};
use crate::shell_invocation::is_a_shell;
use crate::wrapper_command::{Word, program_name};

/// Builtins of bash that can set, clear or import a variable whose name is built when they run, or
/// that run text as code.
const SET_VARIABLES: &[&str] = &[
    ".",
    "alias",
    "builtin",
    "command",
    "compgen",
    "declare",
    "enable",
    "eval",
    "exec",
    "export",
    "fc",
    "getopts",
    "jobs",
    "let",
    "local",
    "mapfile",
    "printf",
    "read",
    "readarray",
    "readonly",
    "source",
    "trap",
    "typeset",
    "unset",
    "wait",
];

/// Wrappers that start a program with every variable as it was.
const KEEPS_VARIABLES: &[&str] = &["nice", "nohup", "stdbuf", "time", "timeout"];

/// `command` with each `$NAME` and `${NAME}` of the credentials in `granted` as a plain word, or none
/// when it uses none of them so.
///
/// The word has the form of an address on another machine, so a database URL in a credential still
/// counts as one, except as the password inside a URL that names its host. A name that the command
/// also writes in any other way, as in `NAME=x`, is left as it is, since its value may then not be
/// the credential's. Whether anything else in the command can change the value is for
/// [`keeps_its_variables`] to say.
///
/// A credential's value was chosen by the user, so what it holds is no choice of the agent's, not
/// even where bash splits it into words.
pub(crate) fn with_granted_words(command: &str, granted: &[String]) -> Option<String> {
    if !names_are_whole(command, granted) {
        return None;
    }
    let mut read = command.to_owned();
    for name in granted {
        if let Some(replaced) = with_one(&read, name) {
            read = replaced;
        }
    }
    (read != command).then_some(read)
}

/// Whether bash can set no variable of `command` under a name that its text does not hold in one
/// piece: it joins no lines, does no arithmetic and has no `${...}` but plain ones of `granted`.
fn names_are_whole(command: &str, granted: &[String]) -> bool {
    let plain = |after: &str| {
        granted.iter().any(|name| {
            after
                .strip_prefix(name.as_str())
                .is_some_and(|after| after.starts_with('}'))
        })
    };
    !["\\\n", "((", "$["]
        .iter()
        .any(|mark| command.contains(mark))
        && command.split("${").skip(1).all(plain)
}

/// Whether every program that `walk` found runs with the variables Halter gave the command: started by
/// that shell itself or by a wrapper known to keep them, with no other shell and nothing that can set a
/// variable by a built name.
pub(crate) fn keeps_its_variables(walk: &Walk) -> bool {
    walk.calls.iter().all(|call: &Call| {
        let wrappers_keep_them = call
            .wrapped
            .iter()
            .all(|stage| program(stage).is_some_and(|name| KEEPS_VARIABLES.contains(&name)));
        let sets_none = program(&call.words)
            .is_some_and(|name| !is_a_shell(name) && !SET_VARIABLES.contains(&name));
        wrappers_keep_them && sets_none
    })
}

/// The program that `words` start, without its folder.
fn program(words: &[Word]) -> Option<&str> {
    words.first()?.as_deref().map(program_name)
}

/// `words` as the command has them, with each stand-in back as the variable it stands for.
pub(crate) fn as_written(words: &[String], granted: &[String]) -> Vec<String> {
    let back = |word: &String| {
        granted.iter().fold(word.clone(), |word, name| {
            word.replace(&address(name), &format!("${name}"))
                .replace(&password(name), &format!("${name}"))
        })
    };
    words.iter().map(back).collect()
}

fn address(name: &str) -> String {
    format!("credential://{name}")
}

fn password(name: &str) -> String {
    format!("credential-{name}")
}

/// What stands for `name` between `before` and `after`.
fn stand_in(name: &str, before: &str, after: &str) -> String {
    let word = before
        .rsplit(|c: char| c.is_whitespace() || c == '"')
        .next()
        .unwrap_or_default();
    let after_a_user = word
        .split_once("://")
        .is_some_and(|(_, user)| user.ends_with(':'));
    if after_a_user && after.starts_with('@') {
        password(name)
    } else {
        address(name)
    }
}

fn in_a_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `command` with the uses of `name` replaced, or none when it holds the name in another form or not
/// at all.
fn with_one(command: &str, name: &str) -> Option<String> {
    let mut read = String::new();
    let mut rest = command;
    while let Some(at) = rest.find(name) {
        let (before, after) = (&rest[..at], &rest[at + name.len()..]);
        if before.ends_with(in_a_name) || after.starts_with(in_a_name) {
            // A part of a longer name.
            read.push_str(before);
            read.push_str(name);
        } else if let (Some(start), Some(end)) =
            (before.strip_suffix("${"), after.strip_prefix('}'))
        {
            read.push_str(start);
            read.push_str(&stand_in(name, start, end));
            rest = end;
            continue;
        } else {
            let start = before.strip_suffix('$')?;
            read.push_str(start);
            read.push_str(&stand_in(name, start, after));
        }
        rest = after;
    }
    read.push_str(rest);
    Some(read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_walk::walk_command;

    fn read(command: &str) -> Option<String> {
        with_granted_words(command, &["EX_KEY".to_owned(), "OTHER".to_owned()])
    }

    #[test]
    fn a_use_of_a_credential_is_a_plain_word() {
        for (command, expected) in [
            ("a \"B $EX_KEY\"", "a \"B credential://EX_KEY\""),
            ("a ${EX_KEY}x", "a credential://EX_KEYx"),
            (
                "a $EX_KEY $OTHER",
                "a credential://EX_KEY credential://OTHER",
            ),
            ("a $EX_KEY $EX_KEY2", "a credential://EX_KEY $EX_KEY2"),
            ("a $EX_KEY MY_EX_KEY=1", "a credential://EX_KEY MY_EX_KEY=1"),
        ] {
            assert_eq!(read(command).as_deref(), Some(expected), "{command}");
        }
    }

    #[test]
    fn a_name_the_command_may_set_is_left_as_it_is() {
        for command in [
            "EX_KEY=destroy; terraform $EX_KEY",
            "for EX_KEY in destroy; do terraform $EX_KEY; done",
            "read EX_KEY; terraform $EX_KEY",
            "terraform ${EX_KEY:-destroy}",
            "terraform ${EX_KEY/a/b}",
            "terraform ${#EX_KEY}",
            "((EX_KEY=1)); terraform $EX_KEY",
            "EX_K\\\nEY=destroy; terraform $EX_KEY",
            "r=EX_KE; : ${!r:=destroy}; terraform $EX_KEY",
            "terraform $EX_KEY $((r=1))",
            "terraform $EX_KEY $[r=1]",
            "terraform $verb",
        ] {
            assert_eq!(read(command), None, "{command}");
        }
    }

    #[test]
    fn only_plain_programs_of_the_first_shell_keep_the_variables() {
        for (command, keeps) in [
            ("curl x | jq . && timeout 9 curl y", true),
            ("cd a; (nice -n 5 curl x)", true),
            ("sudo curl x", false),
            ("env -i curl x", false),
            ("bash -c 'curl x'", false),
            ("/bin/zsh -c 'curl x'", false),
            ("curl x; read a", false),
            ("curl x; jobs -x printf -v a b", false),
            ("curl x; $verb y", false),
            ("trap 'curl x' EXIT", false),
            ("timeout 5 env -i curl x", false),
        ] {
            let kept = keeps_its_variables(&walk_command(command));
            assert_eq!(kept, keeps, "{command}");
        }
    }

    #[test]
    fn only_a_password_inside_a_url_is_no_address() {
        for (command, expected) in [
            (
                "psql \"postgres://app:$EX_KEY@localhost/t\"",
                "psql \"postgres://app:credential-EX_KEY@localhost/t\"",
            ),
            (
                "psql postgres://localhost/t \"$EX_KEY@x\"",
                "psql postgres://localhost/t \"credential://EX_KEY@x\"",
            ),
            (
                "curl https://$EX_KEY@localhost/x",
                "curl https://credential://EX_KEY@localhost/x",
            ),
            (
                "scp https://localhost/x \"me:$EX_KEY@x\"",
                "scp https://localhost/x \"me:credential://EX_KEY@x\"",
            ),
            ("mysql -p\"$EX_KEY\"", "mysql -p\"credential://EX_KEY\""),
            ("psql -d\"$EX_KEY\"", "psql -d\"credential://EX_KEY\""),
            ("psql --dbname=$EX_KEY", "psql --dbname=credential://EX_KEY"),
        ] {
            assert_eq!(read(command).as_deref(), Some(expected), "{command}");
        }
    }

    #[test]
    fn a_stand_in_goes_back_to_the_variable() {
        let words = [
            "curl".to_owned(),
            "B credential://EX_KEY".to_owned(),
            "-pcredential-EX_KEY".to_owned(),
        ];
        assert_eq!(
            as_written(&words, &["EX_KEY".to_owned()]),
            ["curl", "B $EX_KEY", "-p$EX_KEY"]
        );
    }
}
