//! The config of an MCP server as the settings page shows it while it is written: with a row of
//! dots in the place of each key.

use crate::server_config::assignment;

/// What stands for a key, however long it is.
const HIDDEN: &str = "••••••••";

/// The parts of a config whose values are keys.
const WITH_KEYS: [&str; 2] = ["env", "headers"];

/// `text`, which may break off anywhere, with each value of `env` and `headers` hidden, or in a
/// command each value that is set before its program.
pub(super) fn with_keys_hidden(text: &str) -> String {
    if text.trim_start().starts_with('{') {
        json_with_keys_hidden(text)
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
}

fn json_with_keys_hidden(text: &str) -> String {
    let mut shown = String::new();
    let mut open: Vec<Open> = Vec::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        let holds_keys = open.last().is_some_and(|open| {
            let is_name = open.is_object && open.name.is_none();
            open.has_keys && !is_name
        });
        match letter {
            '{' | '[' => {
                let has_keys = open.last().is_some_and(|open| {
                    let name = open.name.as_deref();
                    open.has_keys || name.is_some_and(|name| WITH_KEYS.contains(&name))
                });
                open.push(Open {
                    is_object: letter == '{',
                    name: None,
                    has_keys,
                });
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
                if holds_keys && !inside.is_empty() {
                    shown.push_str(HIDDEN);
                } else {
                    shown.push_str(&inside);
                }
                if is_closed {
                    shown.push('"');
                }
                if let Some(open) = open.last_mut().filter(|open| open.name.is_none()) {
                    open.name = Some(inside);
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
    loop {
        let word = rest.trim_start();
        shown.push_str(&rest[..rest.len() - word.len()]);
        let word = &word[..end_of_word(word)];
        rest = &rest[rest.len() - rest.trim_start().len() + word.len()..];
        match assignment(word) {
            Some((name, "")) => {
                shown.push_str(name);
                shown.push('=');
            }
            Some((name, _)) => {
                shown.push_str(name);
                shown.push('=');
                shown.push_str(HIDDEN);
            }
            None => {
                shown.push_str(word);
                shown.push_str(rest);
                return shown;
            }
        }
    }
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
    fn a_key_without_its_quotes_is_hidden_too() {
        let config = r#"{"env": {"A": made-up, "B": "x"}, "url": "y"}"#;
        assert_eq!(
            with_keys_hidden(config),
            r#"{"env": {"A": ••••••••, "B": "••••••••"}, "url": "y"}"#
        );
    }
}
