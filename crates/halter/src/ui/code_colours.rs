//! Colours for code in replies, by the language its block names, drawn from the theme's own
//! colours so every pair keeps its contrast.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::str::FromStr;
use std::sync::OnceLock;

use ratatui::style::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::{self, ScopeSelectors, StyleModifier, ThemeItem};
use syntect::parsing::SyntaxSet;

use crate::ui::theme::Theme;

/// What a piece of code is, which picks its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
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

impl Role {
    /// The role's colour in `theme`.
    pub(crate) fn colour(self, theme: &Theme) -> Color {
        match self {
            Role::Plain => theme.text,
            Role::Comment => theme.faint,
            Role::Text => theme.green,
            Role::Keyword => theme.teal,
            Role::Constant => theme.amber,
            Role::Function => theme.sand,
        }
    }
}

/// One line of code as runs of one role each.
pub(crate) type ColouredLine = Vec<(Role, String)>;

/// The most code blocks kept coloured, far more than a session holds. A reply is laid out again for
/// each piece of it that streams in and for each new size of the window, so each block is coloured
/// once and kept.
const KEPT_BLOCKS: usize = 4096;

thread_local! {
    // The screen is drawn from one thread, so its kept colours live there.
    static KEPT: RefCell<Kept> = RefCell::new(Kept::new(KEPT_BLOCKS));
}

/// Coloured blocks by a hash of their language and text. Past its capacity the block used
/// longest ago goes.
struct Kept {
    capacity: usize,
    // Each block with the use count at its last use.
    blocks: HashMap<u64, (Rc<Vec<ColouredLine>>, u64)>,
    uses: u64,
}

impl Kept {
    fn new(capacity: usize) -> Kept {
        Kept {
            capacity,
            blocks: HashMap::new(),
            uses: 0,
        }
    }

    fn get(&mut self, key: u64) -> Option<Rc<Vec<ColouredLine>>> {
        self.uses += 1;
        let (block, last_use) = self.blocks.get_mut(&key)?;
        *last_use = self.uses;
        Some(Rc::clone(block))
    }

    fn insert(&mut self, key: u64, block: Rc<Vec<ColouredLine>>) {
        if self.blocks.len() >= self.capacity {
            let oldest = self
                .blocks
                .iter()
                .min_by_key(|(_, (_, last_use))| *last_use)
                .map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                self.blocks.remove(&oldest);
            }
        }
        self.uses += 1;
        self.blocks.insert(key, (block, self.uses));
    }
}

/// The lines of a code block in `language`, coloured, or none when the language is not one
/// Halter knows. Colouring can't fail on any text: a line it can't read stays plain.
pub(crate) fn coloured_lines(language: &str, lines: &[&str]) -> Option<Rc<Vec<ColouredLine>>> {
    let syntaxes = syntaxes();
    let syntax = syntaxes.find_syntax_by_token(known_name(language))?;
    let mut hasher = DefaultHasher::new();
    (language, lines).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(kept) = KEPT.with(|kept| kept.borrow_mut().get(key)) {
        return Some(kept);
    }
    let roles = roles();
    let mut highlighter = HighlightLines::new(syntax, roles);
    let coloured: Vec<ColouredLine> = lines
        .iter()
        .map(|line| {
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
    let coloured = Rc::new(coloured);
    KEPT.with(|kept| kept.borrow_mut().insert(key, Rc::clone(&coloured)));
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

/// A highlighting theme whose colours stand for roles, by their red value, so the screen's
/// own theme picks the real colours.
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
    fn names_models_use_reach_a_grammar_and_an_unknown_language_stays_plain() {
        assert!(coloured_lines("ts", &["const a = 1;"]).is_some());
        assert!(coloured_lines("shell", &["ls -la"]).is_some());
        assert!(coloured_lines("no-such-language", &["x"]).is_none());
        assert!(coloured_lines("", &["x"]).is_none());
    }

    fn block(text: &str) -> Rc<Vec<ColouredLine>> {
        Rc::new(vec![vec![(Role::Plain, text.to_owned())]])
    }

    #[test]
    fn kept_blocks_past_the_capacity_drop_the_one_used_longest_ago() {
        let mut kept = Kept::new(2);
        kept.insert(1, block("one"));
        kept.insert(2, block("two"));
        assert!(kept.get(1).is_some());

        kept.insert(3, block("three"));

        assert!(kept.get(2).is_none());
        assert!(kept.get(1).is_some());
        assert!(kept.get(3).is_some());
    }

    #[test]
    fn each_role_has_its_own_theme_colour() {
        let theme = crate::ui::theme::DARK;
        let roles = [
            Role::Plain,
            Role::Comment,
            Role::Text,
            Role::Keyword,
            Role::Constant,
            Role::Function,
        ];
        for role in roles {
            assert_eq!(
                role_of(highlighting::Style {
                    foreground: role_colour(role),
                    ..highlighting::Style::default()
                }),
                role
            );
        }
        let colours: std::collections::HashSet<_> = roles
            .iter()
            .map(|role| format!("{:?}", role.colour(&theme)))
            .collect();
        assert_eq!(colours.len(), roles.len());
    }
}
