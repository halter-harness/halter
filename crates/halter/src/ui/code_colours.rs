//! Colours for code in replies, by the language its block names, drawn from the theme's own
//! colours so every pair keeps its contrast.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use halter_pages::code_colours::{self, ColouredLine, Role};
use ratatui::style::Color;

use crate::ui::theme::Theme;

/// The colour of a piece of code with this `role` in `theme`.
pub(crate) fn colour_of(role: Role, theme: &Theme) -> Color {
    match role {
        Role::Plain => theme.text,
        Role::Comment => theme.faint,
        Role::Text => theme.green,
        Role::Keyword => theme.teal,
        Role::Constant => theme.amber,
        Role::Function => theme.sand,
    }
}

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
/// Halter knows.
pub(crate) fn coloured_lines(language: &str, lines: &[&str]) -> Option<Rc<Vec<ColouredLine>>> {
    let mut hasher = DefaultHasher::new();
    (language, lines).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(kept) = KEPT.with(|kept| kept.borrow_mut().get(key)) {
        return Some(kept);
    }
    let coloured = Rc::new(code_colours::coloured_lines(language, lines)?);
    KEPT.with(|kept| kept.borrow_mut().insert(key, Rc::clone(&coloured)));
    Some(coloured)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let colours: std::collections::HashSet<_> = roles
            .iter()
            .map(|role| format!("{:?}", colour_of(*role, &theme)))
            .collect();
        assert_eq!(colours.len(), roles.len());
    }
}
