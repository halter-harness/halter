//! The part of the model page where the user gives Halter an API key.

use ratatui::crossterm::event::KeyCode;

use crate::key_test::KeyToAdd;
use crate::pasted_key::PastedKey;
use crate::ui::columns::Value;
use crate::ui::key_hints::KeyHint;
use crate::ui::model_page::{Asked, Drawn, column, cursor};
use crate::ui::theme::Theme;

/// The providers to add a key for, and the key that is pasted for one of them.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AddKey {
    providers: Vec<KeyToAdd>,
    /// Where Halter stores a key, as in `the macOS Keychain`.
    place: &'static str,
    chosen: usize,
    paste: Option<Paste>,
}

/// The key that is pasted for the chosen provider.
#[derive(Debug, Clone, PartialEq, Default)]
struct Paste {
    key: PastedKey,
    stands: Stands,
}

/// How far a pasted key is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Stands {
    #[default]
    Written,
    /// Its provider is asked about it.
    Tested,
    /// It was not saved, for the reason in these sentences.
    NotSaved(String),
}

impl AddKey {
    pub(super) fn new(providers: Vec<KeyToAdd>, place: &'static str) -> AddKey {
        AddKey {
            providers,
            place,
            chosen: 0,
            paste: None,
        }
    }

    /// Takes a key press. `Asked::Close` closes this part and not the whole page.
    pub(super) fn take_key(&mut self, code: KeyCode) -> Asked {
        let Some(paste) = &mut self.paste else {
            let last = self.providers.len().saturating_sub(1);
            match code {
                // `q` is a letter that a key pasted too soon can have.
                KeyCode::Esc => return Asked::Close,
                KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
                KeyCode::Down => self.chosen = (self.chosen + 1).min(last),
                KeyCode::Enter => self.paste = Some(Paste::default()),
                _ => {}
            }
            return Asked::Nothing;
        };
        if code == KeyCode::Esc {
            self.paste = None;
            return Asked::Nothing;
        }
        if paste.stands == Stands::Tested {
            return Asked::Nothing;
        }
        match code {
            KeyCode::Char(letter) => {
                paste.key.push(letter);
                paste.stands = Stands::Written;
            }
            KeyCode::Backspace => {
                paste.key.pop();
                paste.stands = Stands::Written;
            }
            KeyCode::Enter if paste.key.can_be_a_key() => {
                paste.stands = Stands::Tested;
                if let Some(of) = self.providers.get(self.chosen) {
                    return Asked::TestKey(*of, paste.key.clone());
                }
            }
            KeyCode::Enter if paste.key.length() > 0 => {
                paste.stands = Stands::NotSaved(
                    "This is no API key: a key is one word of plain letters, digits and signs. \
                     Paste it again."
                        .to_owned(),
                );
            }
            _ => {}
        }
        Asked::Nothing
    }

    /// Takes a pasted key, in place of what was written before.
    pub(super) fn take_paste(&mut self, text: &str) {
        if let Some(paste) = &mut self.paste
            && paste.stands != Stands::Tested
        {
            *paste = Paste {
                key: PastedKey::pasted(text),
                stands: Stands::Written,
            };
        }
    }

    /// Whether the user waits for the answer about a key.
    pub(super) fn is_testing(&self) -> bool {
        let paste = self.paste.as_ref();
        paste.is_some_and(|paste| paste.stands == Stands::Tested)
    }

    /// Says why the key was not saved.
    pub(super) fn not_saved(&mut self, why: String) {
        if let Some(paste) = &mut self.paste {
            paste.stands = Stands::NotSaved(why);
        }
    }

    pub(super) fn keys(&self, send: &str, narrow: bool) -> Vec<KeyHint> {
        match &self.paste {
            None => vec![KeyHint::new(send, "paste a key")],
            Some(_) if self.is_testing() => Vec::new(),
            Some(_) if narrow => vec![KeyHint::new(send, "test and save it")],
            Some(_) => vec![KeyHint::new(send, "test the key and save it")],
        }
    }

    /// What the escape key does.
    pub(super) fn escape(&self) -> &'static str {
        match self.paste {
            Some(_) => "go back without saving",
            None => "go back",
        }
    }

    pub(super) fn draw(&self, page: &mut Drawn) {
        match (&self.paste, self.providers.get(self.chosen)) {
            (Some(paste), Some(of)) => self.draw_paste(paste, *of, page),
            _ => self.draw_providers(page),
        }
    }

    fn draw_providers(&self, page: &mut Drawn) {
        let theme = page.theme;
        page.title("Add an API key");
        page.sentence(
            "A key in an environment variable comes before one that Halter saved, so a provider \
             with such a variable is not in this list.",
        );
        page.gap(1);
        let rows: Vec<_> = self.providers.iter().map(|of| row(*of, theme)).collect();
        let columns = [
            column("Provider", 0),
            column("API key", 1),
            column("Make a key at", 2),
        ];
        page.table(&columns, &rows, Some(self.chosen));
    }

    fn draw_paste(&self, paste: &Paste, of: KeyToAdd, page: &mut Drawn) {
        let name = of.provider.name;
        page.title(&format!("Add an API key for {name}"));
        page.sentence(&format!(
            "Make a key at {}, then paste it here.",
            address(of)
        ));
        page.gap(1);
        let from = page.lines.len();
        if of.is_stored {
            page.sentence("It takes the place of the key that is saved now.");
            page.gap(1);
        }
        let hidden = "•".repeat(paste.key.length().min(page.room() - 1));
        let shown = (!self.is_testing()).then(cursor);
        page.written(&hidden, shown, "Paste the key");
        let says = match &paste.stands {
            Stands::Written => None,
            Stands::Tested => Some(format!("Halter asks {name} about the key.")),
            Stands::NotSaved(why) => Some(why.clone()),
        };
        if let Some(says) = says {
            page.gap(1);
            page.sentence(&says);
        }
        page.chosen = from..page.lines.len();
        page.gap(1);
        page.sentence(&format!(
            "The key is stored in {}. Commands the model runs can't read it.",
            self.place
        ));
        page.gap(1);
        page.sentence("Halter tests the key with one free API request before saving it.");
    }
}

fn row(of: KeyToAdd, theme: &Theme) -> Vec<Value> {
    let key = if of.is_stored {
        "saved by Halter"
    } else {
        "none"
    };
    vec![
        (of.provider.name.to_owned(), theme.text),
        (key.to_owned(), theme.quiet),
        (address(of).to_owned(), theme.quiet),
    ]
}

/// The page where the user makes a key, short enough to read.
fn address(of: KeyToAdd) -> &'static str {
    let page = of.provider.key_page;
    page.strip_prefix("https://").unwrap_or(page)
}

/// Whom the page can take a key for, in a few words.
pub(super) fn words_for(providers: &[KeyToAdd]) -> String {
    let new: Vec<_> = providers.iter().filter(|of| !of.is_stored).collect();
    let names: Vec<_> = new.iter().take(3).map(|of| of.provider.name).collect();
    match (names.split_last(), new.len() - names.len()) {
        (None, _) => "In place of one that Halter saved.".to_owned(),
        (Some(_), rest @ 1..) => format!("For {} and {rest} more.", names.join(", ")),
        (Some((last, [])), 0) => format!("For {last}."),
        (Some((last, before)), 0) => format!("For {} and {last}.", before.join(", ")),
    }
}
