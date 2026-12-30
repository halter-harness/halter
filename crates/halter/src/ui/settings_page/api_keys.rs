//! The settings page's list of stored API keys, by provider and by account.

use std::path::PathBuf;

use halter_core::key_address::KeyAddress;
use halter_models::KnownProvider;

use halter_core::key_store::valid_account_name;
use ratatui::crossterm::event::KeyCode;

use crate::pasted_key::PastedKey;
use crate::stored_keys::saved_key_summary;

use super::{
    Appearance, Asked, InForce, KeyHint, KeyNames, Line, OnReturn, OpenSheet, PageLines, Question,
    Removal, Row, SettingsPage, Sheet, Table, Theme, display_width, paragraph, title,
    with_unseen_written_out, writing_row,
};

/// An account operation requested from the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ask {
    /// To remove a stored API key account for a provider.
    Remove { address: KeyAddress, name: String },
    /// To test a pasted API key for a provider and save it under the given account name.
    Add {
        /// The provider's name on the screen, as in "Anthropic".
        provider_name: String,
        /// The account name the user chose.
        account_name: String,
        /// The pasted key to test.
        key: PastedKey,
    },
    /// To rename a stored API key account.
    Rename {
        /// The address where the account is stored.
        address: KeyAddress,
        /// The current account name.
        old_name: String,
        /// The new account name.
        new_name: String,
    },
}

pub(super) const NAME_RULE: &str =
    "Use 1 to 40 letters, digits, hyphens or underscores. The name default is reserved.";

/// The stored keys of one provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderAccounts {
    /// The provider's name on a screen.
    pub(crate) name: String,
    /// The address its keys belong to.
    pub(crate) address: KeyAddress,
    /// Every account name stored for this provider, in alphabetical order.
    pub(crate) accounts: Vec<String>,
    /// Which provider can check another key at this address, if any.
    pub(crate) catalog: Option<&'static KnownProvider>,
    /// The accounts that cannot be removed or renamed, each with what uses it.
    pub(crate) in_use: Vec<KeyUse>,
}

/// A saved key that something goes by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyUse {
    /// The account name.
    pub(crate) name: String,
    /// What uses it.
    pub(crate) by: KeyUser,
}

/// What goes by a saved key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyUser {
    /// The model of this session, of a change to come in it or of new sessions.
    Session,
    /// A model that the policy file names a profile for.
    Helper {
        /// What the model does, as in "reviewer".
        role: &'static str,
        /// The profile file.
        profile: PathBuf,
    },
}

impl KeyUser {
    /// That the key is in use, and what to do before it can go.
    pub(crate) fn words(&self) -> String {
        match self {
            KeyUser::Session => "This saved key is in use. Choose another key in /model before \
                                 renaming or removing it."
                .to_owned(),
            KeyUser::Helper { role, profile } => format!(
                "The {role} uses this saved key. Name another key in {} before renaming or \
                 removing it.",
                profile.display()
            ),
        }
    }
}

/// The row that opens the list.
pub(super) fn settings_row(providers: &[ProviderAccounts], in_force: &InForce) -> Row {
    let saved: Vec<_> = providers
        .iter()
        .filter(|provider| !provider.accounts.is_empty())
        .map(|provider| format!("{} {}", provider.name, provider.accounts.len()))
        .collect();
    let value = if in_force.key_problem.is_some() {
        "Unavailable".to_owned()
    } else if saved.is_empty() {
        "None".to_owned()
    } else {
        saved.join(", ")
    };
    let about = in_force.key_problem.clone().unwrap_or_else(|| {
        "Add, rename or remove saved keys here. Use /model to change the key a model uses."
            .to_owned()
    });
    Row {
        name: "API keys".to_owned(),
        value,
        about: vec![about],
        does: "open the API keys".to_owned(),
        then: OnReturn::Open(Sheet::ApiKeys),
        more: Vec::new(),
        removes: None,
    }
}

/// The rows of the provider list, without the row that adds a key.
pub(super) fn provider_rows(providers: &[ProviderAccounts]) -> Vec<Row> {
    providers.iter().map(provider_row).collect()
}

fn provider_row(provider: &ProviderAccounts) -> Row {
    let accounts = saved_key_summary(&provider.accounts);
    Row {
        name: provider.name.clone(),
        value: accounts,
        more: Vec::new(),
        about: vec![if provider.accounts.is_empty() {
            format!(
                "{} is set up, but Halter has no saved key for it. Open it to save one.",
                provider.name
            )
        } else {
            format!("{} keys go to {} only.", provider.name, provider.address)
        }],
        does: format!("open {}", provider.name),
        then: OnReturn::Open(Sheet::ApiKeysProvider(provider.name.clone())),
        removes: None,
    }
}

/// The row that adds a key for another provider.
pub(super) fn add_provider_row(problem: Option<&str>) -> Row {
    Row {
        name: "Add a key for another provider".to_owned(),
        value: String::new(),
        about: vec![
            problem
                .unwrap_or("Halter checks a key with its provider before saving it.")
                .to_owned(),
        ],
        does: "choose a provider".to_owned(),
        then: problem.map_or(OnReturn::Open(Sheet::ApiKeysAdd), |_| OnReturn::Nothing),
        more: Vec::new(),
        removes: None,
    }
}

/// The rows of the account list for one provider, without the row that adds another key.
fn account_rows(provider: &ProviderAccounts) -> Vec<Row> {
    provider.accounts.iter().map(|name| {
        let in_use = provider.in_use.iter().find(|used| used.name == *name);
        let about = if name == "default" {
            "This is the original saved key. To change it, use Halter's existing key replacement flow.".to_owned()
        } else if let Some(used) = in_use {
            used.by.words()
        } else {
            format!("{name} is saved for {} only.", provider.address)
        };
        Row {
            name: name.clone(),
            value: String::new(),
            more: Vec::new(),
            about: vec![about],
            does: String::new(),
            then: OnReturn::Nothing,
            removes: (name != "default" && in_use.is_none())
                .then(|| Removal::ApiKeyAccount(provider.address.clone(), name.clone())),
        }
    }).collect()
}

/// The row that adds another key for this provider.
pub(super) fn add_account_row(provider: &ProviderAccounts) -> Row {
    Row {
        name: if provider.accounts.is_empty() {
            "Add a key"
        } else {
            "Add another key"
        }
        .to_owned(),
        value: String::new(),
        about: vec![format!(
            "Choose a name for a {} key. Halter checks the key before saving it.",
            provider.name
        )],
        does: format!("add a key for {}", provider.name),
        then: OnReturn::Open(Sheet::ApiKeysAddName {
            provider: provider.name.clone(),
            typed: String::new(),
        }),
        more: Vec::new(),
        removes: None,
    }
}

impl SettingsPage {
    pub(super) fn key_in_accounts(&mut self, code: KeyCode, look: Appearance) -> Option<Asked> {
        match &self.sheet().sheet {
            Sheet::ApiKeysAddName { .. } | Sheet::ApiKeysAddKey { .. } => {
                Some(self.key_while_adding(code))
            }
            Sheet::ApiKeysRename { .. } => Some(self.key_while_renaming(code)),
            Sheet::ApiKeysProvider(_) if matches!(code, KeyCode::Char('r' | 'R')) => {
                Some(self.account_shortcut(code, look))
            }
            _ => None,
        }
    }
    fn key_while_adding(&mut self, code: KeyCode) -> Asked {
        match &self.sheet().sheet {
            Sheet::ApiKeysAddName { provider, typed } => {
                let provider = provider.clone();
                let mut typed = typed.clone();
                match code {
                    KeyCode::Enter => {
                        let name = typed.trim().to_owned();
                        if !valid_account_name(&name) {
                            self.said = Some(NAME_RULE.to_owned());
                            return Asked::Nothing;
                        }
                        // Check the name is not already taken for this provider.
                        let taken = self
                            .in_force
                            .key_providers
                            .iter()
                            .any(|p| p.name == provider && p.accounts.contains(&name));
                        if taken {
                            self.said = Some(format!(
                                "There is already a key named {name} for {provider}. Pick another name."
                            ));
                            return Asked::Nothing;
                        }
                        self.open.push(OpenSheet::new(
                            Sheet::ApiKeysAddKey {
                                provider,
                                name,
                                typed: PastedKey::default(),
                                testing: false,
                            },
                            0,
                        ));
                        self.said = None;
                        return Asked::Nothing;
                    }
                    KeyCode::Char(letter) => {
                        typed.push(letter);
                    }
                    KeyCode::Backspace => {
                        typed.pop();
                    }
                    _ => return Asked::Nothing,
                }
                self.said = None;
                self.sheet_mut().sheet = Sheet::ApiKeysAddName { provider, typed };
                Asked::Nothing
            }
            Sheet::ApiKeysAddKey { .. } => {
                let Sheet::ApiKeysAddKey {
                    provider,
                    name,
                    typed,
                    testing,
                } = &mut self.sheet_mut().sheet
                else {
                    return Asked::Nothing;
                };
                if *testing {
                    return Asked::Nothing;
                }
                match code {
                    KeyCode::Enter if typed.can_be_a_key() => {
                        *testing = true;
                        return Asked::ApiKey(Ask::Add {
                            provider_name: provider.clone(),
                            account_name: name.clone(),
                            key: std::mem::take(typed),
                        });
                    }
                    KeyCode::Enter => {
                        self.said = Some("Paste an API key first. It must be one word of visible ASCII characters.".to_owned());
                        return Asked::Nothing;
                    }
                    KeyCode::Char(letter) => typed.push(letter),
                    KeyCode::Backspace => typed.pop(),
                    _ => return Asked::Nothing,
                }
                self.said = None;
                Asked::Nothing
            }
            _ => Asked::Nothing,
        }
    }
    fn key_while_renaming(&mut self, code: KeyCode) -> Asked {
        match &self.sheet().sheet {
            Sheet::ApiKeysRename {
                provider,
                address,
                old_name,
                typed,
            } => {
                let (provider, address, old_name, mut typed) = (
                    provider.clone(),
                    address.clone(),
                    old_name.clone(),
                    typed.clone(),
                );
                match code {
                    KeyCode::Enter => {
                        let new = typed.trim().to_owned();
                        if new == old_name {
                            self.open.pop();
                            return Asked::Nothing;
                        }
                        if !valid_account_name(&new) {
                            self.said = Some(NAME_RULE.to_owned());
                            return Asked::Nothing;
                        }
                        let question = Question::RetireAccount {
                            address,
                            name: old_name,
                            rename: Some(new),
                        };
                        self.open.push(OpenSheet::new(Sheet::Question(question), 0));
                        return Asked::Nothing;
                    }
                    KeyCode::Char(letter) => typed.push(letter),
                    KeyCode::Backspace => {
                        typed.pop();
                    }
                    _ => return Asked::Nothing,
                }
                self.said = None;
                self.sheet_mut().sheet = Sheet::ApiKeysRename {
                    provider,
                    address,
                    old_name,
                    typed,
                };
                Asked::Nothing
            }
            _ => Asked::Nothing,
        }
    }
    fn account_shortcut(&mut self, code: KeyCode, look: Appearance) -> Asked {
        match &self.sheet().sheet {
            Sheet::ApiKeysProvider(provider_name) if matches!(code, KeyCode::Char('r' | 'R')) => {
                let rows = self.rows(look);
                let row = rows.get(self.sheet().chosen);
                if let Some(row) = row
                    && let Some(Removal::ApiKeyAccount(address, old_name)) = &row.removes
                {
                    let provider = provider_name.clone();
                    let old_name = old_name.clone();
                    self.open.push(OpenSheet::new(
                        Sheet::ApiKeysRename {
                            provider,
                            address: address.clone(),
                            old_name,
                            typed: String::new(),
                        },
                        0,
                    ));
                }
                Asked::Nothing
            }
            _ => Asked::Nothing,
        }
    }
}

impl SettingsPage {
    pub(super) fn account_form_lines(
        &self,
        width: usize,
        room: usize,
        theme: &Theme,
    ) -> Option<PageLines> {
        match &self.sheet().sheet {
            Sheet::ApiKeysAddName { provider, typed } => {
                let (lines, field) = name_field(
                    &format!("Add a key for {provider}"),
                    NAME_RULE,
                    typed,
                    self.said.as_deref(),
                    width,
                    room,
                    theme,
                );
                let end = lines.len();
                Some(PageLines::all_in_sight(lines, field..end))
            }
            Sheet::ApiKeysAddKey {
                provider,
                name,
                typed,
                testing,
            } => {
                let (lines, field) = paste_field(
                    &format!("Add a key for {provider}, named {name}"),
                    provider,
                    (typed, *testing),
                    self.said.as_deref(),
                    width,
                    room,
                    theme,
                );
                let end = lines.len();
                Some(PageLines::all_in_sight(lines, field..end))
            }
            Sheet::ApiKeysRename {
                provider,
                old_name,
                typed,
                ..
            } => {
                let (lines, field) = name_field(
                    &format!("Rename {old_name} for {provider}"),
                    NAME_RULE,
                    typed,
                    self.said.as_deref(),
                    width,
                    room,
                    theme,
                );
                let end = lines.len();
                Some(PageLines::all_in_sight(lines, field..end))
            }
            _ => None,
        }
    }
}

/// A name input field for API keys, like `text_field` but with a custom heading and prompt.
fn name_field(
    heading: &str,
    prompt: &str,
    typed: &str,
    said: Option<&str>,
    width: usize,
    room: usize,
    theme: &Theme,
) -> (Vec<Line<'static>>, usize) {
    let mut lines = vec![title(heading), Line::default()];
    lines.extend(paragraph(prompt, room, theme.quiet));
    lines.push(Line::default());
    let shown = with_unseen_written_out(typed);
    let mut end = shown.as_str();
    while display_width(end) > room.saturating_sub(1) {
        let mut letters = end.chars();
        letters.next();
        end = letters.as_str();
    }
    let field_line = lines.len();
    lines.push(writing_row(end, true, width, theme));
    if let Some(said) = said {
        lines.push(Line::default());
        lines.extend(paragraph(said, room, theme.text));
    }
    (lines, field_line)
}

/// A paste input field for API keys, with the key hidden and instructions.
fn paste_field(
    heading: &str,
    provider: &str,
    input: (&PastedKey, bool),
    said: Option<&str>,
    width: usize,
    room: usize,
    theme: &Theme,
) -> (Vec<Line<'static>>, usize) {
    let (typed, testing) = input;
    let mut lines = vec![title(heading), Line::default()];
    let key_page = halter_models::KNOWN_PROVIDERS
        .iter()
        .find(|p| p.name == provider)
        .map_or("", |p| p.key_page);
    lines.extend(paragraph(
        &format!("Make a key at {key_page}, then paste it here."),
        room,
        theme.quiet,
    ));
    lines.push(Line::default());
    // Hide the key: show dots instead of the actual characters.
    let hidden = "•".repeat(typed.length().min(room.saturating_sub(1)));
    let field_line = lines.len();
    lines.push(writing_row(&hidden, !testing, width, theme));
    let said = if testing {
        Some("Testing the key with its provider…")
    } else {
        said
    };
    if let Some(said) = said {
        lines.push(Line::default());
        lines.extend(paragraph(said, room, theme.text));
    }
    lines.push(Line::default());
    lines.extend(paragraph(
        "Halter tests the key with one free API request before saving it.",
        room,
        theme.quiet,
    ));
    (lines, field_line)
}

pub(super) fn table(sheet: &Sheet, in_force: &InForce) -> Table {
    match sheet {
        Sheet::ApiKeys => {
            let mut rows = provider_rows(&in_force.key_providers);
            let problem = in_force.key_problem.as_deref().or_else(|| {
                in_force
                    .only_local
                    .is_on()
                    .then_some("Local only is on. Halter cannot check a hosted API key here.")
            });
            rows.push(add_provider_row(problem));
            Table {
                headings: vec!["Provider", "Saved keys"],
                rows,
            }
        }
        Sheet::ApiKeysProvider(provider_name) => {
            let provider = in_force
                .key_providers
                .iter()
                .find(|p| p.name == *provider_name);
            let rows = match provider {
                Some(p) => {
                    let mut rows = account_rows(p);
                    if in_force.key_problem.is_none()
                        && !in_force.only_local.is_on()
                        && p.catalog.is_some()
                    {
                        rows.push(add_account_row(p));
                    }
                    rows
                }
                None => Vec::new(),
            };
            Table {
                headings: vec!["Saved key"],
                rows,
            }
        }
        Sheet::ApiKeysAdd => {
            let rows: Vec<Row> = halter_models::KNOWN_PROVIDERS
                .iter()
                .map(|p| {
                    let accounts = in_force
                        .key_providers
                        .iter()
                        .find(|stored| stored.name == p.name)
                        .map_or_else(|| "None".to_owned(), |provider| saved_key_summary(&provider.accounts));
                    Row {
                        name: p.name.to_owned(),
                        value: accounts,
                        about: vec![format!(
                            "Add a key for {}. The key is tested with one free request before it is saved.",
                            p.name
                        )],
                        does: format!("add a key for {}", p.name),
                        then: OnReturn::Open(Sheet::ApiKeysAddName {
                            provider: p.name.to_owned(),
                            typed: String::new(),
                        }),
                        more: vec![p.key_page.strip_prefix("https://").unwrap_or(p.key_page).to_owned()],
                        removes: None,
                    }
                })
                .collect();
            Table {
                headings: vec!["Provider", "Accounts", "Make a key at"],
                rows,
            }
        }
        _ => Table {
            headings: Vec::new(),
            rows: Vec::new(),
        },
    }
}

impl SettingsPage {
    /// Shows what became of an add. A saved key is selected in the refreshed account list.
    pub(crate) fn key_add_result(
        &mut self,
        provider: &str,
        name: &str,
        saved: Result<(), String>,
        inventory: Result<Vec<ProviderAccounts>, String>,
    ) {
        if !self.waits_for_key(provider, name) {
            return;
        }
        self.in_force.take_key_inventory(inventory);
        if let Err(why) = saved {
            if let Sheet::ApiKeysAddKey { testing, .. } = &mut self.sheet_mut().sheet {
                *testing = false;
            }
            self.said = Some(why);
        } else {
            self.open.truncate(2);
            let chosen = self
                .in_force
                .key_providers
                .iter()
                .find(|p| p.name == provider)
                .and_then(|p| p.accounts.iter().position(|account| account == name))
                .unwrap_or_default();
            self.open.push(OpenSheet::new(
                Sheet::ApiKeysProvider(provider.to_owned()),
                chosen,
            ));
            self.said = Some(match &self.in_force.key_problem {
                Some(why) => {
                    format!("Saved {name}, but the list could not be refreshed: {why}.")
                }
                None => format!("Saved {name}. This session's key did not change."),
            });
        }
    }
}

impl SettingsPage {
    pub(super) fn account_form_keys(&self, names: &KeyNames) -> Option<Vec<KeyHint>> {
        match &self.sheet().sheet {
            Sheet::ApiKeysAddName { .. } => Some(vec![KeyHint::new(names.send, "go on")]),
            Sheet::ApiKeysRename { .. } => Some(vec![KeyHint::new(names.send, "save the name")]),
            Sheet::ApiKeysAddKey { testing: true, .. } => Some(Vec::new()),
            Sheet::ApiKeysAddKey { .. } => {
                Some(vec![KeyHint::new(names.send, "test and save the key")])
            }
            _ => None,
        }
    }

    pub(super) fn account_row_keys(row: Option<&Row>, keys: &mut Vec<KeyHint>) {
        if row.is_some_and(|row| row.removes.is_some()) {
            keys.push(KeyHint::new("r", "rename it"));
        }
    }
}
