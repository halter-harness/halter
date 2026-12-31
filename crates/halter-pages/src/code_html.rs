//! Writes a code block of a document as HTML.

use std::fmt::Write as _;

use crate::code_colours::{Role, coloured_lines};
use crate::escaped::escaped;

/// The code block `code` as HTML, coloured when Halter knows the language that `info`, the words
/// after its fence, starts with.
pub(crate) fn code_html(info: &str, code: &str) -> String {
    let language = info
        .split(|character: char| character.is_whitespace() || character == ',')
        .next()
        .unwrap_or_default();
    let lines: Vec<&str> = code.lines().collect();
    let mut html = "<pre><code>".to_owned();
    match coloured_lines(language, &lines) {
        None => html.push_str(&escaped(code)),
        Some(lines) => {
            for line in lines {
                for (role, text) in line {
                    let text = escaped(&text);
                    // Writing to a String cannot fail.
                    let _ = match class(role) {
                        None => write!(html, "{text}"),
                        Some(class) => write!(html, "<span class=\"{class}\">{text}</span>"),
                    };
                }
                html.push('\n');
            }
        }
    }
    html.push_str("</code></pre>\n");
    html
}

/// What the style of a page calls `role`, or none for plain code.
fn class(role: Role) -> Option<&'static str> {
    match role {
        Role::Plain => None,
        Role::Comment => Some("comment"),
        Role::Text => Some("string"),
        Role::Keyword => Some("keyword"),
        Role::Constant => Some("constant"),
        Role::Function => Some("function"),
    }
}
