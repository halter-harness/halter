//! Tells what each piece of a code block is, by the language its block names, for whoever colours
//! it.

use std::str::FromStr;
use std::sync::OnceLock;

use syntect::easy::HighlightLines;
use syntect::highlighting::{self, ScopeSelectors, StyleModifier, ThemeItem};
use syntect::parsing::SyntaxSet;

/// What a piece of code is, which picks its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Anything the other roles don't name.
    Plain,
    /// A comment.
    Comment,
    /// A string.
    Text,
    /// A keyword, such as `def` or `fn`.
    Keyword,
    /// A number, a built-in constant or a type's name.
    Constant,
    /// A function's name.
    Function,
}

/// One line of code as runs of one role each.
pub type ColouredLine = Vec<(Role, String)>;

/// The longest line that is coloured, in bytes. The time for one grows with the square of its longest
/// word, and a line that nobody reads, such as a packed file, needs no colours.
const LONGEST_COLOURED: usize = 2000;

/// The lines of a code block in `language`, each piece with its role, or none when the language is
/// not one Halter knows. It can't fail on any text: a line that is very long or that it can't read
/// stays plain.
pub fn coloured_lines(language: &str, lines: &[&str]) -> Option<Vec<ColouredLine>> {
    let syntaxes = syntaxes();
    let syntax = syntaxes.find_syntax_by_token(known_name(language))?;
    let mut highlighter = HighlightLines::new(syntax, roles());
    let coloured = lines
        .iter()
        .map(|line| {
            if line.len() > LONGEST_COLOURED {
                return vec![(Role::Plain, (*line).to_owned())];
            }
            // The grammars expect each line to end in a line break.
            let with_break = format!("{line}\n");
            match highlighter.highlight_line(&with_break, syntaxes) {
                Ok(pieces) => pieces
                    .into_iter()
                    .map(|(style, text)| (role_of(style), text.trim_end_matches('\n').to_owned()))
                    .filter(|(_, text)| !text.is_empty())
                    .collect(),
                Err(_) => vec![(Role::Plain, (*line).to_owned())],
            }
        })
        .collect();
    Some(coloured)
}

/// The name the grammars know a language by, for the names models also use.
fn known_name(language: &str) -> &str {
    match language {
        // The bundled grammars have no TypeScript, and JavaScript's colours fit it well.
        "ts" | "typescript" | "tsx" | "jsx" => "js",
        "shell" | "zsh" | "console" => "sh",
        other => other,
    }
}

/// The bundled grammars, read once.
fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// A highlighting theme whose colours stand for roles, by their red value, so whoever
/// shows the code picks the real colours.
fn roles() -> &'static highlighting::Theme {
    static ROLES: OnceLock<highlighting::Theme> = OnceLock::new();
    ROLES.get_or_init(|| {
        let item = |selectors: &str, role: Role| ThemeItem {
            scope: ScopeSelectors::from_str(selectors).expect("the selectors are written here"),
            style: StyleModifier {
                foreground: Some(role_colour(role)),
                background: None,
                font_style: None,
            },
        };
        highlighting::Theme {
            scopes: vec![
                item("comment", Role::Comment),
                item("string", Role::Text),
                item("keyword, storage", Role::Keyword),
                item(
                    "constant, entity.name.type, entity.name.class, support.type, support.class",
                    Role::Constant,
                ),
                item(
                    "entity.name.function, support.function, variable.function",
                    Role::Function,
                ),
            ],
            ..highlighting::Theme::default()
        }
    })
}

/// The stand-in colour for a role.
fn role_colour(role: Role) -> highlighting::Color {
    let r = match role {
        Role::Plain => 0,
        Role::Comment => 1,
        Role::Text => 2,
        Role::Keyword => 3,
        Role::Constant => 4,
        Role::Function => 5,
    };
    highlighting::Color {
        r,
        g: 0,
        b: 0,
        a: 255,
    }
}

/// The role a highlighted piece stands for.
fn role_of(style: highlighting::Style) -> Role {
    match style.foreground.r {
        1 => Role::Comment,
        2 => Role::Text,
        3 => Role::Keyword,
        4 => Role::Constant,
        5 => Role::Function,
        _ => Role::Plain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role_of_piece(lines: &[ColouredLine], piece: &str) -> Role {
        lines
            .iter()
            .flatten()
            .find(|(_, text)| text.contains(piece))
            .unwrap_or_else(|| panic!("{piece:?} is in {lines:?}"))
            .0
    }

    #[test]
    fn python_gets_its_keywords_strings_comments_and_names_coloured() {
        let lines = coloured_lines(
            "python",
            &[
                "def visit(node):",
                "    # walk on",
                "    return \"done\" + 1",
            ],
        )
        .unwrap();

        assert_eq!(role_of_piece(&lines, "def"), Role::Keyword);
        assert_eq!(role_of_piece(&lines, "visit"), Role::Function);
        assert_eq!(role_of_piece(&lines, "walk"), Role::Comment);
        assert_eq!(role_of_piece(&lines, "done"), Role::Text);
        assert_eq!(role_of_piece(&lines, "1"), Role::Constant);
        assert_eq!(role_of_piece(&lines, "node"), Role::Plain);
    }

    #[test]
    fn the_text_of_each_line_comes_back_whole_and_without_its_break() {
        let code = ["fn main() {", "    let x = 1;", "}"];
        let lines = coloured_lines("rust", &code).unwrap();

        let rebuilt: Vec<String> = lines
            .iter()
            .map(|line| line.iter().map(|(_, text)| text.as_str()).collect())
            .collect();
        assert_eq!(rebuilt, code);
    }

    #[test]
    fn a_very_long_line_stays_plain_and_the_ones_around_it_do_not() {
        let line = |length: usize| format!("fn {}", "a".repeat(length - 3));
        let (longest, longer) = (line(LONGEST_COLOURED), line(LONGEST_COLOURED + 1));
        let lines = coloured_lines("rust", &[&longest, &longer, "fn b"]).unwrap();
        assert_eq!(lines[0][0], (Role::Keyword, "fn".to_owned()));
        assert_eq!(lines[1], [(Role::Plain, longer)]);
        assert_eq!(lines[2][0], (Role::Keyword, "fn".to_owned()));
    }

    #[test]
    fn names_models_use_reach_a_grammar_and_an_unknown_language_stays_plain() {
        assert!(coloured_lines("ts", &["const a = 1;"]).is_some());
        assert!(coloured_lines("shell", &["ls -la"]).is_some());
        assert!(coloured_lines("no-such-language", &["x"]).is_none());
        assert!(coloured_lines("", &["x"]).is_none());
    }
}
