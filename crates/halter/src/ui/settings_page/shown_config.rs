//! The config of an MCP server as the settings page shows it while it is written: with a row of
//! dots in the place of each key.

use halter_core::policy::ends_like_a_credential;

use crate::key_in_word::{is_flag_for_a_key, key_in};
use crate::server_config::{assignment, is_an_entry};

/// What stands for a key, however long it is.
const HIDDEN: &str = "••••••••";

/// The parts of a config whose values are keys.
const WITH_KEYS: [&str; 2] = ["env", "headers"];

/// `text`, which may break off anywhere, with each value of `env` and `headers` hidden, or in a
/// command each value that is set before its program. So is what is named like a key, and what
/// looks like one in an argument or an address.
pub(super) fn with_keys_hidden(text: &str) -> String {
    if text.trim_start().starts_with('{') {
        json_with_keys_hidden(text, Vec::new())
    } else if is_an_entry(text) {
        json_with_keys_hidden(text, vec![Open::new(true, false)])
    } else {
        command_with_keys_hidden(text)
    }
}

/// An object or a list that is open where the text is read.
struct Open {
    is_object: bool,
    /// The name of the value that comes next, once it was read.
    name: Option<String>,
    has_keys: bool,
    /// Whether the last text in the list was a flag that a key follows.
    awaits_a_key: bool,
}

impl Open {
    fn new(is_object: bool, has_keys: bool) -> Open {
        Open {
            is_object,
            name: None,
            has_keys,
            awaits_a_key: false,
        }
    }

    /// Whether the text that starts where the reading is names the value after it.
    fn is_at_a_name(&self) -> bool {
        self.is_object && self.name.is_none()
    }

    /// Whether every value where the reading is counts as a key.
    fn is_at_a_key(&self) -> bool {
        let name = self.name.as_deref().unwrap_or_default();
        let is_named_so = ends_like_a_credential(&name.to_ascii_uppercase());
        !self.is_at_a_name() && (self.has_keys || is_named_so)
    }

    /// `text`, a value in quotes, as it is shown.
    fn shown(&mut self, text: &str) -> String {
        let follows_its_flag = self.awaits_a_key && !text.starts_with('-');
        self.awaits_a_key = !self.is_object && is_flag_for_a_key(text);
        if text.is_empty() {
            String::new()
        } else if self.is_at_a_key() || follows_its_flag {
            HIDDEN.to_owned()
        } else if self.name.as_deref() == Some("command") {
            // A whole command can stand where only its program belongs.
            command_with_keys_hidden(text)
        } else {
            word_with_its_key_hidden(text)
        }
    }
}

fn word_with_its_key_hidden(word: &str) -> String {
    match key_in(word) {
        Some(key) => format!("{}{HIDDEN}{}", &word[..key.start], &word[key.end..]),
        None => word.to_owned(),
    }
}

fn json_with_keys_hidden(text: &str, mut open: Vec<Open>) -> String {
    let mut shown = String::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        let holds_keys = open.last().is_some_and(Open::is_at_a_key);
        match letter {
            '{' | '[' => {
                let has_keys = open.last().is_some_and(|open| {
                    let name = open.name.as_deref();
                    open.has_keys || name.is_some_and(|name| WITH_KEYS.contains(&name))
                });
                open.push(Open::new(letter == '{', has_keys));
                shown.push(letter);
            }
            '}' | ']' => {
                open.pop();
                shown.push(letter);
            }
            ',' => {
                if let Some(open) = open.last_mut() {
                    open.name = None;
                }
                shown.push(letter);
            }
            '"' => {
                let mut inside = String::new();
                let mut is_closed = false;
                while let Some(letter) = letters.next() {
                    if letter == '"' {
                        is_closed = true;
                        break;
                    }
                    inside.push(letter);
                    if letter == '\\' {
                        inside.extend(letters.next());
                    }
                }
                shown.push('"');
                match open.last_mut() {
                    Some(open) if open.is_at_a_name() => {
                        shown.push_str(&inside);
                        open.name = Some(inside);
                    }
                    Some(open) => shown.push_str(&open.shown(&inside)),
                    None => shown.push_str(&inside),
                }
                if is_closed {
                    shown.push('"');
                }
            }
            letter if holds_keys && (letter.is_alphanumeric() || "-_.".contains(letter)) => {
                // A key that lacks its quotes.
                while letters.next_if(|next| !",}]\n".contains(*next)).is_some() {}
                shown.push_str(HIDDEN);
            }
            letter => shown.push(letter),
        }
    }
    shown
}

fn command_with_keys_hidden(text: &str) -> String {
    let mut shown = String::new();
    let mut rest = text;
    let mut is_before_the_program = true;
    let mut awaits_a_key = false;
    while !rest.is_empty() {
        let start = rest.len() - rest.trim_start().len();
        let (space, after) = rest.split_at(start);
        let (word, after) = after.split_at(end_of_word(after));
        shown.push_str(space);
        rest = after;
        let assigned = assignment(word).filter(|_| is_before_the_program);
        is_before_the_program = assigned.is_some();
        let word_shown = match assigned {
            Some((name, "")) => format!("{name}="),
            Some((name, _)) => format!("{name}={HIDDEN}"),
            None if awaits_a_key && !word.is_empty() && !word.starts_with('-') => HIDDEN.to_owned(),
            None => word_with_its_key_hidden(word),
        };
        shown.push_str(&word_shown);
        awaits_a_key = is_flag_for_a_key(word);
    }
    shown
}

/// Where the first word of `text` ends, which may have spaces in quotes.
fn end_of_word(text: &str) -> usize {
    let mut quote = None;
    let mut letters = text.char_indices();
    while let Some((at, letter)) = letters.next() {
        match quote {
            Some(open) if letter == open => quote = None,
            None if letter.is_whitespace() => return at,
            None if matches!(letter, '\'' | '"') => quote = Some(letter),
            Some('\'') => {}
            Some(_) | None if letter == '\\' => {
                letters.next();
            }
            Some(_) | None => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_never_shown_however_much_of_the_config_is_there() {
        let config = r#"{ "mcpServers": { "linear": {
  "command": "npx", "args": ["-y", "linear-mcp@2.3.1"],
  "env": { "LINEAR_API_KEY": "made-\"up\"-key", "PORT": 80123, "NAMES": ["made-up"] },
  "headers": { "Authorization": "Bearer made-up" }, "type": "stdio" } } }"#;
        let whole = with_keys_hidden(config);
        assert_eq!(
            whole,
            r#"{ "mcpServers": { "linear": {
  "command": "npx", "args": ["-y", "linear-mcp@2.3.1"],
  "env": { "LINEAR_API_KEY": "••••••••", "PORT": ••••••••, "NAMES": ["••••••••"] },
  "headers": { "Authorization": "••••••••" }, "type": "stdio" } } }"#
        );
        for (end, _) in config.char_indices() {
            let shown = with_keys_hidden(&config[..end]);
            for part in ["made", "up", "801", "Bearer"] {
                assert!(!shown.contains(part), "{shown}");
            }
        }
    }

    #[test]
    fn a_key_before_a_command_is_never_shown() {
        for (command, shown) in [
            (
                "A_KEY=made-up  B='made up' /opt/serve C=3",
                "A_KEY=••••••••  B=•••••••• /opt/serve C=3",
            ),
            (r#"A="made \" up" serve"#, "A=•••••••• serve"),
            (r"A=made\ up serve", "A=•••••••• serve"),
            ("A=", "A="),
            ("A='made up", "A=••••••••"),
            ("  serve A=1", "  serve A=1"),
            ("https://mcp.example/a?b=c", "https://mcp.example/a?b=c"),
            ("", ""),
        ] {
            assert_eq!(with_keys_hidden(command), shown);
        }
    }

    #[test]
    fn a_key_in_an_argument_or_an_address_is_never_shown() {
        for (config, shown) in [
            (
                r#"{"command": "a", "args": ["--api-key", "made-up", "b", "--token", "-c"]}"#,
                r#"{"command": "a", "args": ["--api-key", "••••••••", "b", "--token", "-c"]}"#,
            ),
            (
                r#"{"args": ["--header", "Authorization: Bearer made-up"], "apiKey": "made-up"}"#,
                r#"{"args": ["--header", "Authorization: ••••••••"], "apiKey": "••••••••"}"#,
            ),
            (
                r#"{"command": "serve --token made-up --db a://b:1@c", "url": "a?key=made"}"#,
                r#"{"command": "serve --token •••••••• --db a://b:••••••••@c", "url": "a?key=••••••••"}"#,
            ),
            (
                r#""linear": {"command": "npx", "env": {"A": "made-up"}}"#,
                r#""linear": {"command": "npx", "env": {"A": "••••••••"}}"#,
            ),
            (r#""env": {"A": "made-up"#, r#""env": {"A": "••••••••"#),
            (
                "serve -v --token 'made up' -e A_KEY=made-up --key -b c",
                "serve -v --token •••••••• -e A_KEY=•••••••• --key -b c",
            ),
            (
                "https://a.example?api_key=made-up",
                "https://a.example?api_key=••••••••",
            ),
        ] {
            assert_eq!(with_keys_hidden(config), shown);
            for (end, _) in config.char_indices() {
                let shown = with_keys_hidden(&config[..end]);
                assert!(!shown.contains("made"), "{shown}");
            }
        }
    }

    #[test]
    fn a_key_without_its_quotes_is_hidden_too() {
        let config = r#"{"env": {"A": made-up, "B": "x"}, "url": "y"}"#;
        assert_eq!(
            with_keys_hidden(config),
            r#"{"env": {"A": ••••••••, "B": "••••••••"}, "url": "y"}"#
        );
    }
}
