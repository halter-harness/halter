//! Reads a whole file of Git's settings as Git does, whoever wrote it, for what it has Git run.

use std::iter::Peekable;
use std::str::Chars;

use crate::nested_git::settings::setting_starts_no_program;

/// What settings name that can change what Git runs, each as it is written.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Named {
    /// Files with more settings.
    pub(crate) files: Vec<String>,
    /// The words that hold a path, in the settings that can start a program.
    pub(crate) programs: Vec<String>,
}

/// What the settings in `text` name. Git stops at a line that it can't read, and so does this.
pub(crate) fn named_by_settings(text: &[u8]) -> Named {
    let text = String::from_utf8_lossy(text).replace("\r\n", "\n");
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut reader = Reader {
        rest: text.chars().peekable(),
        section: String::new(),
    };
    let mut named = Named::default();
    while let Some((name, value)) = reader.next_setting() {
        let is_include = name.rsplit_once('.').is_some_and(|(section, key)| {
            key == "path" && (section == "include" || section.starts_with("includeif."))
        });
        // A folder that the user trusts is no program.
        if is_include && !value.is_empty() {
            named.files.push(value);
        } else if !name.starts_with("safe.") && !setting_starts_no_program(&name, &value) {
            named.programs.extend(paths_in(&value));
        }
    }
    named
}

/// The paths among the words of `value`, which can be a command for the shell.
fn paths_in(value: &str) -> Vec<String> {
    let ends_a_word =
        |character: char| character.is_whitespace() || "'\"`!;&|()<>=".contains(character);
    // A path with a space in it stands alone, as the value of `core.hooksPath` does.
    let words = value.split(ends_a_word).chain([value]);
    let in_home = |word: &str| {
        let home = ["$HOME/", "${HOME}/"];
        let rest = home.iter().find_map(|start| word.strip_prefix(start));
        rest.map_or_else(|| word.to_owned(), |rest| format!("~/{rest}"))
    };
    let mut paths: Vec<String> = words
        .map(in_home)
        .filter(|word| word.starts_with('/') || word.starts_with("~/"))
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

struct Reader<'a> {
    rest: Peekable<Chars<'a>>,
    /// The section's name, as it starts the name of each setting in it. Git reads it in any letter case,
    /// so it is in small letters, but for a name in quotes.
    section: String,
}

impl Reader<'_> {
    /// The next setting, as its whole name and its value. None at the end, and where Git can't read on.
    fn next_setting(&mut self) -> Option<(String, String)> {
        loop {
            let next = self.rest.next()?;
            if next.is_whitespace() {
                continue;
            }
            match next {
                '#' | ';' => while self.rest.next_if(|&next| next != '\n').is_some() {},
                '[' => self.section = self.head()?,
                _ if next.is_ascii_alphabetic() => {
                    let key = format!("{next}{}", self.name("-"));
                    let name = format!("{}.{}", self.section, key.to_ascii_lowercase());
                    return Some((name, self.value()?));
                }
                _ => return None,
            }
        }
    }

    /// The letters and digits that come next, with those in `also`.
    fn name(&mut self, also: &str) -> String {
        let belongs = |next: &char| next.is_ascii_alphanumeric() || also.contains(*next);
        std::iter::from_fn(|| self.rest.next_if(belongs)).collect()
    }

    fn skip_blanks(&mut self) {
        while self
            .rest
            .next_if(|next| [' ', '\t'].contains(next))
            .is_some()
        {}
    }

    /// The rest of a section's head, after its first bracket.
    fn head(&mut self) -> Option<String> {
        let mut section = self.name("-.").to_ascii_lowercase();
        self.skip_blanks();
        if self.rest.next_if_eq(&'"').is_some() {
            section.push('.');
            loop {
                match self.rest.next()? {
                    '"' => break,
                    '\n' => return None,
                    '\\' => section.push(self.rest.next()?),
                    other => section.push(other),
                }
            }
        }
        (self.rest.next()? == ']').then_some(section)
    }

    /// The value of a setting, up to the end of its line, or of the last one that a backslash joins to it.
    fn value(&mut self) -> Option<String> {
        self.skip_blanks();
        match self.rest.next() {
            None | Some('\n') => return Some(String::new()),
            Some('=') => {}
            Some(_) => return None,
        }
        let mut value = String::new();
        // Blanks count only when something comes after them.
        let mut blanks = String::new();
        let mut is_quoted = false;
        loop {
            let next = match self.rest.next() {
                None | Some('\n') => return (!is_quoted).then_some(value),
                Some(next) => next,
            };
            if next.is_whitespace() && !is_quoted {
                if !value.is_empty() {
                    blanks.push(next);
                }
                continue;
            }
            if ['#', ';'].contains(&next) && !is_quoted {
                while self.rest.next_if(|&next| next != '\n').is_some() {}
                continue;
            }
            value.push_str(&std::mem::take(&mut blanks));
            match next {
                '"' => is_quoted = !is_quoted,
                '\\' => match self.rest.next()? {
                    '\n' => {}
                    't' => value.push('\t'),
                    'n' => value.push('\n'),
                    'b' => value.push('\u{8}'),
                    other @ ('"' | '\\') => value.push(other),
                    _ => return None,
                },
                other => value.push(other),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(text: &str) -> Vec<String> {
        named_by_settings(text.as_bytes()).files
    }

    fn programs(text: &str) -> Vec<String> {
        named_by_settings(text.as_bytes()).programs
    }

    #[test]
    fn a_file_with_more_settings_is_found_in_each_way_to_write_it() {
        for text in [
            "[include]\n\tpath = ~/more\n",
            "[include] # mine\n path = ~/more # and why\n",
            "[include] path = ~/more",
            "[INCLUDE]\r\nPath=\"~/more\" ; why\r\n",
            "\u{feff}[include]\npath = ~/mo\\\nre\n",
            "[includeIf \"gitdir:~/a \\\"b\\\"/\"] path = ~/more\n",
            "[alias]\n\tlong = log \\\n\t--oneline\n[include]path=~/more",
            "[core]\n\tbare\n; note\n[include]\n\tpath = ~/more\n",
        ] {
            assert_eq!(files(text), ["~/more"], "{text}");
        }
        assert_eq!(files("[include]\n\tpath = a  b \n"), ["a  b"]);
        let escaped = files(r"[include] path = a\tb\nc\bd\\e");
        assert_eq!(escaped, ["a\tb\nc\u{8}d\\e"]);
        for text in [
            "[include]\n\tpath =\n",
            "[include]\n# path = ~/more\n",
            "[include \"x\"]\n\tpath = ~/more\n",
            // Git reads none of these.
            "[include\npath = ~/more\n",
            "[include]\n\tpath ~/more\n",
            "[include]\n\tpath = \"~/more\n",
            "[include]\n\tpath = \\more\n",
            "[a \"b\n\"]\n[include]\n\tpath = ~/more\n",
            "[a]\n\t1 = b\n[include]\n\tpath = ~/more\n",
        ] {
            assert_eq!(files(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn a_program_is_found_in_a_command_for_the_shell_too() {
        for (value, found) in [
            ("/opt/watch", vec!["/opt/watch"]),
            (
                "~/bin/watch --all",
                vec!["~/bin/watch", "~/bin/watch --all"],
            ),
            ("!/opt/helper", vec!["/opt/helper"]),
            ("sh -c '. $HOME/a;${HOME}/b'", vec!["~/a", "~/b"]),
            ("\\\"/opt/a b\\\" -x", vec!["/opt/a"]),
            ("watchman", vec![]),
        ] {
            let text = format!("[core]\n\tfsmonitor = \"{value}\"\n");
            assert_eq!(programs(&text), found, "{value}");
        }
        assert_eq!(
            programs("[user]\n\tname = /a\n[safe]\n\tdirectory = /b\n"),
            [""; 0]
        );
    }
}
