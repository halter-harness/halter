//! The settings page's steps that add an MCP server: its config, the package to install, the keys
//! it still needs and the hosts it reaches.

use halter_core::policy::{Policy, ServerPlace};
use ratatui::crossterm::event::KeyCode;
use ratatui::text::Line;

use super::shown_config::with_keys_hidden;
use super::{InForce, OnReturn, Row, Sheet, paragraph, title, writing_row};
use crate::server_config::{
    Hidden, NoConfig, PackageProgram, PackageSource, Runs, ServerConfig, read_config,
};
use crate::server_setup::NewServer;
use crate::ui::item_lines::{MARGIN, TEXT_START, pieces};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::theme::Theme;

/// The longest config that the page takes. One of a single server has a few hundred characters.
const LONGEST_CONFIG: usize = 20_000;

/// The most rows of a config in sight. The last ones are, since that is where one types.
const MOST_ROWS: usize = 12;

/// A step in adding a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AddServer {
    /// The text field for its config, with what is there so far.
    Config(Hidden),
    /// The user installs its package.
    Install {
        /// The config as they gave it.
        text: Hidden,
        config: ServerConfig,
        /// What installs the package.
        command: String,
    },
    /// The text field for the first key it wants, with what is there so far.
    Key { server: NewServer, typed: Hidden },
    /// The text field for the hosts it reaches, with what is there so far.
    Hosts { server: NewServer, typed: String },
}

/// What a key comes to in a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stepped {
    /// The step is there with another text.
    To(AddServer),
    /// Another step follows.
    Next(AddServer),
    /// The step goes on, for this reason.
    Because(String),
    /// Halter looks for the server that this describes.
    Find(ServerConfig),
    /// The server has all it needs.
    Add(NewServer),
    /// This text goes to the clipboard.
    Copy(String),
    Nothing,
}

/// The row that adds a server.
pub(super) fn add_row() -> Row {
    Row {
        name: "Add a server".to_owned(),
        value: String::new(),
        more: Vec::new(),
        about: vec![
            "Takes the JSON config from a server's README, its command or its URL. You see what \
             it is before Halter starts it, and its tools before the model does."
                .to_owned(),
        ],
        does: "add a server".to_owned(),
        then: OnReturn::Open(Sheet::AddServer(Box::new(AddServer::Config(Hidden(
            String::new(),
        ))))),
        removes: None,
    }
}

/// What follows once `server` was found or was given a key.
pub(super) fn next_after(server: NewServer) -> Stepped {
    if server.wanted.is_empty() {
        return match server.place {
            ServerPlace::Local(_) => {
                let typed = String::new();
                Stepped::Next(AddServer::Hosts { server, typed })
            }
            ServerPlace::Hosted { .. } | ServerPlace::GitHub { .. } => Stepped::Add(server),
        };
    }
    let typed = Hidden(String::new());
    Stepped::Next(AddServer::Key { server, typed })
}

impl AddServer {
    /// Whether what is being added is in the policy file by now.
    pub(super) fn is_in(&self, mut has: impl FnMut(&str) -> bool) -> bool {
        match self {
            AddServer::Config(_) => false,
            AddServer::Install { config, .. } => has(&config.name),
            AddServer::Key { server, .. } | AddServer::Hosts { server, .. } => has(&server.name),
        }
    }

    /// Whether it follows on another step, so that return waits until it was in sight a moment.
    pub(super) fn follows(&self) -> bool {
        !matches!(self, AddServer::Config(_))
    }

    /// Takes a key, while the policy file holds `policy`.
    pub(super) fn take_key(&self, code: KeyCode, policy: &Policy) -> Stepped {
        match code {
            KeyCode::Enter => self.go_on(policy),
            KeyCode::Char(letter) => match self {
                AddServer::Install { command, .. } if matches!(letter, 'c' | 'C') => {
                    Stepped::Copy(command.clone())
                }
                AddServer::Install { .. } => Stepped::Nothing,
                AddServer::Config(_) | AddServer::Key { .. } | AddServer::Hosts { .. } => {
                    self.with(&letter.to_string())
                }
            },
            KeyCode::Backspace => {
                let mut step = self.clone();
                match &mut step {
                    AddServer::Config(Hidden(text))
                    | AddServer::Key {
                        typed: Hidden(text),
                        ..
                    }
                    | AddServer::Hosts { typed: text, .. } => {
                        text.pop();
                    }
                    AddServer::Install { .. } => return Stepped::Nothing,
                }
                Stepped::To(step)
            }
            _ => Stepped::Nothing,
        }
    }

    /// Puts `text`, which was typed or pasted, at the end of the text field.
    pub(super) fn with(&self, text: &str) -> Stepped {
        let mut step = self.clone();
        match &mut step {
            AddServer::Config(Hidden(config)) => {
                let lines = text.replace("\r\n", "\n").replace('\r', "\n");
                let lines = lines.replace('\t', "    ");
                config.extend(lines.chars().filter(|c| *c == '\n' || !c.is_control()));
                if config.len() > LONGEST_CONFIG {
                    return Stepped::Because(
                        "That is too long for the config of a server, so nothing of it was taken."
                            .to_owned(),
                    );
                }
            }
            AddServer::Key {
                typed: Hidden(key), ..
            } => key.extend(text.chars().filter(|c| !c.is_control())),
            AddServer::Hosts { typed, .. } => {
                let spaced = text.chars().map(|c| if c.is_control() { ' ' } else { c });
                typed.extend(spaced);
            }
            AddServer::Install { .. } => return Stepped::Nothing,
        }
        Stepped::To(step)
    }

    fn go_on(&self, policy: &Policy) -> Stepped {
        match self {
            AddServer::Config(Hidden(text)) if text.trim().is_empty() => Stepped::Nothing,
            AddServer::Config(Hidden(text)) => match read_config(text) {
                Ok(config) if policy.extensions.servers.contains_key(&config.name) => {
                    Stepped::Because(format!(
                        "policy.toml has an MCP server {} already. Give this one another name in \
                         its JSON config, or press e in the list of servers to change that one.",
                        config.name
                    ))
                }
                Ok(config) => Stepped::Find(config),
                // A terminal that doesn't mark a paste sends its line breaks as return.
                Err(NoConfig::Unfinished) => {
                    Stepped::To(AddServer::Config(Hidden(text.clone() + "\n")))
                }
                Err(NoConfig::Because(why)) => Stepped::Because(why),
            },
            AddServer::Install { config, .. } => Stepped::Find(config.clone()),
            AddServer::Key { server, typed } => {
                let Some(wanted) = server.wanted.first() else {
                    return next_after(server.clone());
                };
                let mut server = server.clone();
                match typed.0.trim() {
                    "" if wanted.is_optional => {
                        server.wanted.remove(0);
                    }
                    "" => {
                        return Stepped::Because(format!(
                            "{} gets {}, so enter its value first.",
                            server.name, wanted.name
                        ));
                    }
                    key => {
                        let name = wanted.name.clone();
                        server.give(&name, Hidden(key.to_owned()));
                    }
                }
                next_after(server)
            }
            AddServer::Hosts { server, typed } => {
                let mut server = server.clone();
                let hosts = typed.split([' ', ',']).filter(|host| !host.is_empty());
                server.reach(hosts.map(str::to_owned).collect());
                Stepped::Add(server)
            }
        }
    }

    /// The step that follows once the package of its config was not found, which `command` installs.
    pub(super) fn with_install(&self, config: ServerConfig, command: String) -> Stepped {
        match self {
            AddServer::Config(text) => Stepped::Next(AddServer::Install {
                text: text.clone(),
                config,
                command,
            }),
            AddServer::Install { .. } => Stepped::Because(
                "Halter doesn't find it yet. Run the command above in another terminal, then \
                 press return here."
                    .to_owned(),
            ),
            AddServer::Key { .. } | AddServer::Hosts { .. } => Stepped::Nothing,
        }
    }

    /// The keys that act on the step, each with what it does.
    pub(super) fn keys(&self, names: &KeyNames) -> Vec<KeyHint> {
        match self {
            AddServer::Config(_) | AddServer::Key { .. } => vec![KeyHint::new(names.send, "go on")],
            AddServer::Install { .. } => vec![
                KeyHint::new(names.send, "find the installed server"),
                KeyHint::new("c", "copy the install command"),
            ],
            AddServer::Hosts { server, .. } => {
                let adds = format!("add {} and review it", server.name);
                vec![KeyHint::new(names.send, adds)]
            }
        }
    }

    /// The step's lines, with what there is `said` about the last key, and the first that
    /// has to stay in sight in a small window: the row that is being typed or the command to run.
    /// The keys of a server go to the place `keys_go_to`.
    pub(super) fn lines(
        &self,
        in_force: &InForce,
        said: Option<&str>,
        keys_go_to: &str,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, usize) {
        let room = width.saturating_sub(TEXT_START + MARGIN).max(1);
        let heading = format!("Add an MCP server to {}", in_force.project);
        let mut lines = vec![title(&heading), Line::default()];
        let above = match self {
            AddServer::Config(_) | AddServer::Install { .. } => {
                "Paste the JSON config from the server's README, or enter its command or URL."
                    .to_owned()
            }
            AddServer::Key { server, .. } => what_key(server),
            AddServer::Hosts { server, .. } => format!(
                "Enter the hosts that {0} needs, with a space between them, such as \
                 api.example.com. {0} reaches no other. Leave this empty if it needs no network.",
                server.name
            ),
        };
        lines.extend(paragraph(&above, room, theme.quiet));
        lines.push(Line::default());
        let mut acted_on = 0;
        let has_cursor = !matches!(self, AddServer::Install { .. });
        let shown = self.shown();
        let columns = room.saturating_sub(1).max(1);
        let rows: Vec<String> = shown
            .split('\n')
            .flat_map(|line| pieces(line, columns))
            .collect();
        let rows = &rows[rows.len().saturating_sub(MOST_ROWS)..];
        for (index, row) in rows.iter().enumerate() {
            let is_last = index + 1 == rows.len();
            // Where one types comes first, and the rows above it as far as there is room.
            acted_on = lines.len();
            lines.push(writing_row(row, is_last && has_cursor, width, theme));
        }
        if let AddServer::Install {
            config, command, ..
        } = self
        {
            lines.push(Line::default());
            lines.extend(paragraph(&what_to_install(config), room, theme.quiet));
            lines.push(Line::default());
            acted_on = lines.len();
            lines.extend(paragraph(command, room, theme.sand));
        }
        for note in self.notes(keys_go_to) {
            lines.push(Line::default());
            lines.extend(paragraph(&note, room, theme.quiet));
        }
        if let Some(said) = said {
            lines.push(Line::default());
            lines.extend(paragraph(said, room, theme.text));
        }
        (lines, acted_on)
    }

    /// What the text field shows.
    fn shown(&self) -> String {
        match self {
            AddServer::Config(Hidden(text))
            | AddServer::Install {
                text: Hidden(text), ..
            } => with_keys_hidden(text),
            AddServer::Key {
                typed: Hidden(key), ..
            } => "•".repeat(key.chars().count()),
            AddServer::Hosts { typed, .. } => typed.clone(),
        }
    }

    fn notes(&self, keys_go_to: &str) -> Vec<String> {
        let (keys, notes): (Vec<&str>, &[String]) = match self {
            AddServer::Config(_) => return Vec::new(),
            AddServer::Install { config, .. } => {
                let given = config.keys.iter().filter(|(_, key)| key.is_some());
                (given.map(|(name, _)| name.as_str()).collect(), &[])
            }
            AddServer::Key { server, .. } => {
                let wanted = server.wanted.first();
                (
                    wanted
                        .map(|wanted| wanted.name.as_str())
                        .into_iter()
                        .collect(),
                    &server.notes,
                )
            }
            AddServer::Hosts { server, .. } => (
                server.keys.keys().map(String::as_str).collect(),
                &server.notes,
            ),
        };
        let kept = match keys.as_slice() {
            [] => None,
            [key] => Some(format!(
                "{key} goes into {keys_go_to}. policy.toml stores only the variable name."
            )),
            keys => Some(format!(
                "{} go into {keys_go_to}. policy.toml stores only the variable names.",
                keys.join(", ")
            )),
        };
        kept.into_iter().chain(notes.iter().cloned()).collect()
    }
}

/// What the step says of the first key that `server` wants.
fn what_key(server: &NewServer) -> String {
    match server.wanted.first() {
        Some(wanted) if !wanted.is_optional => format!(
            "{} gets {}, and its config has no value for it. Paste the value here.",
            server.name, wanted.name
        ),
        _ => format!(
            "If {} needs a key, paste it here. Leave this empty if it needs none.",
            server.name
        ),
    }
}

fn what_to_install(config: &ServerConfig) -> String {
    let (runner, version) = match &config.runs {
        Runs::Package(PackageProgram { from, version, .. }) => {
            let runner = match from {
                PackageSource::Npm => "npx",
                PackageSource::Python => "uvx",
            };
            (runner, version.is_some())
        }
        Runs::Program(_) | Runs::Hosted(_) => ("It", false),
    };
    let what = if version {
        "this version"
    } else {
        "the package"
    };
    format!(
        "{runner} downloads the package on every start, so Halter can't pin it. Install {what} \
         once, then press return:"
    )
}

#[cfg(test)]
mod tests {
    use super::super::servers::tests::{here, server, with};
    use super::super::tests::{LOOK, at, file, press, press_all, text};
    use super::super::{Asked, OpenSheet, PolicyFile, SettingsPage};
    use super::*;
    use crate::server_config::tests::hidden;
    use crate::server_setup::tests::new_server;
    use crate::server_setup::{Found, WantedKey};
    use crate::ui::key_names::MAC;
    use crate::ui::theme::DARK;
    use ratatui::style::Modifier;
    use ratatui::text::Span;

    const RETURN: KeyCode = KeyCode::Enter;

    /// The page where the config is pasted, with this policy file.
    fn adding(policy: &str) -> SettingsPage {
        let mut page = SettingsPage::new(file(policy), here());
        press_all(&mut page, &[RETURN, RETURN]);
        assert!(text(&page).contains("Add an MCP server to ~/code/dates"));
        page
    }

    fn typed(page: &mut SettingsPage, text: &str) -> Asked {
        let keys: Vec<KeyCode> = text.chars().map(KeyCode::Char).collect();
        press_all(page, &keys)
    }

    /// The page's words, wherever its rows break.
    fn flat(page: &SettingsPage) -> String {
        text(page).split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The rows of the page that show the cursor.
    fn rows_with_a_cursor(page: &SettingsPage) -> Vec<String> {
        let is_cursor = |span: &Span| span.style.add_modifier.contains(Modifier::REVERSED);
        let lines = page.lines(LOOK, 100, &DARK).lines;
        let with_it = lines.iter().filter(|line| line.spans.iter().any(is_cursor));
        with_it
            .map(|line| line.to_string().trim().to_owned())
            .collect()
    }

    fn config_of(asked: &Asked) -> &ServerConfig {
        match asked {
            Asked::FindServer(config) => config,
            other => panic!("{other:?}"),
        }
    }

    fn added(asked: Asked) -> NewServer {
        match asked {
            Asked::AddServer(server, replace) if replace.is_empty() => *server,
            other => panic!("{other:?}"),
        }
    }

    fn wanting(name: &str, is_optional: bool, server: NewServer) -> NewServer {
        let name = name.to_owned();
        NewServer {
            wanted: vec![WantedKey { name, is_optional }],
            ..server
        }
    }

    const LINEAR: &str = r#"{ "mcpServers": { "linear": {
    "command": "npx", "args": ["-y", "linear-mcp@2.3.1"],
    "env": { "LINEAR_API_KEY": "made-up-key" } } } }"#;

    #[test]
    fn a_package_that_is_not_installed_shows_the_command_that_installs_it() {
        let mut page = adding("");
        page.take_paste(&LINEAR.replace('\n', "\r\n"));
        let asked = press(&mut page, RETURN);
        let config = config_of(&asked).clone();
        assert_eq!(config.name, "linear");
        let command = "npm install --prefix ~/mcp/linear linear-mcp@2.3.1";
        assert_eq!(rows_with_a_cursor(&page).len(), 1);
        page.show_found(config.clone(), Found::NotInstalled(command.to_owned()));
        assert_eq!(rows_with_a_cursor(&page).len(), 0);
        assert_eq!(
            text(&page).lines().map(str::trim_end).collect::<Vec<_>>().join("\n"),
            [
                "      Add an MCP server to ~/code/dates",
                "",
                "      Paste the JSON config from the server's README, or enter its command or URL.",
                "",
                "   ┃  { \"mcpServers\": { \"linear\": {",
                "   ┃      \"command\": \"npx\", \"args\": [\"-y\", \"linear-mcp@2.3.1\"],",
                "   ┃      \"env\": { \"LINEAR_API_KEY\": \"••••••••\" } } } }",
                "",
                "      npx downloads the package on every start, so Halter can't pin it. Install this version",
                "      once, then press return:",
                "",
                "      npm install --prefix ~/mcp/linear linear-mcp@2.3.1",
                "",
                "      LINEAR_API_KEY goes into the key store. policy.toml stores only the variable name.",
            ]
            .join("\n")
        );
        let does: Vec<String> = page
            .keys(&MAC, LOOK)
            .into_iter()
            .map(|key| key.does)
            .collect();
        assert_eq!(
            does,
            ["find the installed server", "copy the install command"]
        );
        assert_eq!(
            typed(&mut page, "c"),
            Asked::Copy(command.to_owned(), "the install command")
        );
        assert_eq!(typed(&mut page, "x"), Asked::Nothing);
        assert_eq!(press(&mut page, KeyCode::Backspace), Asked::Nothing);
        assert_eq!(config_of(&press(&mut page, RETURN)), &config);
        page.show_found(config, Found::NotInstalled(command.to_owned()));
        assert!(flat(&page).contains("Halter doesn't find it yet."));
        assert_eq!(page.escape(), "cancel");
    }

    #[test]
    fn a_package_without_a_version_is_installed_as_it_is_now() {
        let mut page = adding("");
        typed(&mut page, "uvx tracker");
        let config = config_of(&press(&mut page, RETURN)).clone();
        page.show_found(
            config,
            Found::NotInstalled("uv tool install tracker".to_owned()),
        );
        assert!(flat(&page).contains("uvx downloads the package on every start"));
        assert!(flat(&page).contains("Install the package once"));
        assert!(!flat(&page).contains("goes into"));
    }

    #[test]
    fn the_lines_of_a_config_can_come_one_by_one_with_return_between() {
        let mut page = adding("");
        for line in LINEAR.lines() {
            typed(&mut page, line);
            if !line.ends_with("} } } }") {
                assert_eq!(press(&mut page, RETURN), Asked::Nothing);
            }
        }
        assert!(!flat(&page).contains("made-up"));
        let asked = press(&mut page, RETURN);
        assert_eq!(
            config_of(&asked).keys["LINEAR_API_KEY"],
            Some(hidden("made-up-key"))
        );
    }

    #[test]
    fn a_config_that_can_not_be_used_stays_with_the_reason_until_the_next_key() {
        let mut page = adding("");
        let empty = text(&page);
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert_eq!(text(&page), empty);
        typed(&mut page, "npx -c x");
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(flat(&page).contains("npx -c x Halter can't tell which package"));
        press(&mut page, KeyCode::Backspace);
        assert!(!flat(&page).contains("can't tell"));
        let room = 20_000 - "npx -c ".len();
        page.take_paste(&"x".repeat(room + 1));
        assert!(flat(&page).contains("too long"));
        assert!(!flat(&page).contains("xx"));
        page.take_paste(&"x".repeat(room));
        assert!(!flat(&page).contains("too long"));

        let mut taken = adding("[mcp.tracker]\nurl = \"https://tracker.example\"\n");
        typed(&mut taken, "/opt/tracker");
        assert_eq!(press(&mut taken, RETURN), Asked::Nothing);
        assert!(flat(&taken).contains("has an MCP server tracker already"));
    }

    #[test]
    fn each_step_asks_for_one_thing_and_the_last_adds_the_server() {
        let mut page = adding("");
        typed(&mut page, "/opt/tracker/serve");
        let config = config_of(&press(&mut page, RETURN)).clone();
        let server = NewServer {
            notes: vec!["Halter has no use for it.".to_owned()],
            ..wanting("B_KEY", false, new_server(&[("A_KEY", "made-up-1")]))
        };
        page.show_found(config, Found::Server(server.clone()));
        let asks = "tracker gets B_KEY, and its config has no value for it. Paste the value here.";
        assert!(flat(&page).contains(asks));
        assert!(flat(&page).contains("B_KEY goes into the key store."));
        assert!(flat(&page).contains("Halter has no use for it."));
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(flat(&page).contains("tracker gets B_KEY, so enter its value first."));
        page.take_paste(" made-up\n");
        typed(&mut page, "-3");
        press(&mut page, KeyCode::Backspace);
        typed(&mut page, "2");
        assert!(text(&page).contains("┃  ••••••••••"), "{}", text(&page));
        assert!(!text(&page).contains("made"));

        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(flat(&page).contains("Enter the hosts that tracker needs"));
        assert!(flat(&page).contains("A_KEY, B_KEY go into the key store."));
        assert!(flat(&page).contains("Halter has no use for it."));
        assert_eq!(page.keys(&MAC, LOOK)[0].does, "add tracker and review it");
        page.take_paste("api.example.com,\n a.example ");
        let mut expected = NewServer {
            wanted: Vec::new(),
            ..server.clone()
        };
        expected
            .keys
            .insert("B_KEY".to_owned(), hidden("made-up-2"));
        expected.reach(vec!["api.example.com".to_owned(), "a.example".to_owned()]);
        assert_eq!(added(press(&mut page, RETURN)), expected);
        assert!(
            text(&page).contains("api.example.com"),
            "the step is still there"
        );
    }

    #[test]
    fn a_server_at_an_address_is_asked_about_a_key_and_no_hosts() {
        for (key, expected) in [("", None), ("made-up", Some("TRACKER_TOKEN"))] {
            let mut page = adding("");
            typed(&mut page, "https://tracker.example/mcp");
            let config = config_of(&press(&mut page, RETURN)).clone();
            let hosted = NewServer {
                place: ServerPlace::Hosted {
                    url: "https://tracker.example/mcp".parse().unwrap(),
                    token: None,
                },
                ..new_server(&[])
            };
            let server = wanting("TRACKER_TOKEN", true, hosted);
            page.show_found(config, Found::Server(server));
            assert!(flat(&page).contains("If tracker needs a key, paste it here."));
            page.take_paste(key);
            let server = added(press(&mut page, RETURN));
            assert_eq!(server.place.credentials(), expected.as_slice());
            assert_eq!(server.keys.len(), expected.iter().len());
        }
    }

    #[test]
    fn return_counts_in_a_later_step_once_it_was_in_sight_a_moment() {
        let mut page = adding("");
        page.drawn_at(at(0), true);
        assert!(page.takes_key_at(RETURN, at(1)));
        typed(&mut page, "/opt/tracker/serve");
        let config = config_of(&press(&mut page, RETURN)).clone();
        page.show_found(config, Found::Server(new_server(&[])));
        page.drawn_at(at(2_000), true);
        assert!(!page.takes_key_at(RETURN, at(2_499)));
        assert!(page.takes_key_at(KeyCode::Char('a'), at(2_100)));
        assert!(page.takes_key_at(RETURN, at(2_500)));
    }

    #[test]
    fn a_key_that_would_take_the_place_of_another_asks_first() {
        let mut page = adding("");
        typed(&mut page, "/opt/tracker/serve");
        let config = config_of(&press(&mut page, RETURN)).clone();
        let server = new_server(&[("A_KEY", "made-up-1"), ("B_KEY", "made-up-2")]);
        page.show_found(config, Found::Server(server.clone()));
        let names = ["A_KEY", "B_KEY"].map(str::to_owned);
        page.ask_to_replace(server.clone(), names.to_vec());
        assert!(flat(&page).contains("Replace the stored B_KEY?"));
        assert!(flat(&page).contains("Another value is stored for B_KEY already."));
        assert_eq!(page.escape(), "go back");
        assert_eq!(
            press(&mut page, KeyCode::Char('y')),
            Asked::AddServer(Box::new(server), names.into())
        );
        assert!(flat(&page).contains("Enter the hosts"), "back at the step");
    }

    #[test]
    fn the_steps_are_over_once_the_server_is_in_the_file() {
        let tracker = || PolicyFile {
            servers: vec![server("tracker", false)],
            ..file("[mcp.tracker]\nurl = \"https://tracker.example\"\n")
        };
        let mut page = adding("");
        page.file_is(tracker(), here(), None, LOOK);
        assert!(text(&page).contains("Paste the JSON config"));
        page.file_is(file(""), here(), None, LOOK);
        typed(&mut page, "npx tracker");
        let config = config_of(&press(&mut page, RETURN)).clone();
        let mut installing = page.clone();
        installing.show_found(config.clone(), Found::NotInstalled("npm".to_owned()));
        page.show_found(config, Found::Server(new_server(&[])));
        for mut page in [installing, page] {
            page.file_is(with(vec![server("docs", false)]), here(), None, LOOK);
            assert!(text(&page).contains("Add an MCP server to"));
            page.file_is(tracker(), here(), None, LOOK);
            assert!(text(&page).contains("Tool definitions"), "back on the list");
        }
    }

    #[test]
    fn a_custom_server_picked_from_the_catalog_ends_in_the_list_once_it_is_added() {
        let mut page = adding("");
        let below = page.open.len() - 1;
        page.open
            .insert(below, OpenSheet::new(Sheet::ServerCatalog, 1));
        typed(&mut page, "npx tracker");
        let config = config_of(&press(&mut page, RETURN)).clone();
        page.show_found(config, Found::NotInstalled("npm".to_owned()));
        let tracker = PolicyFile {
            servers: vec![server("tracker", false)],
            ..file("[mcp.tracker]\nurl = \"https://tracker.example\"\n")
        };
        page.file_is(tracker, here(), None, LOOK);
        assert!(matches!(page.sheet().sheet, Sheet::Servers));
        assert!(text(&page).contains("tracker"));
    }

    #[test]
    fn a_server_that_only_the_open_session_has_can_be_added_again() {
        let mut page = adding("");
        typed(&mut page, "npx tracker");
        let config = config_of(&press(&mut page, RETURN)).clone();
        page.show_found(config, Found::NotInstalled("npm install".to_owned()));
        page.file_is(with(vec![server("tracker", false)]), here(), None, LOOK);
        assert!(text(&page).contains("npm install"), "{}", text(&page));
    }

    #[test]
    fn a_long_config_shows_its_last_rows() {
        let mut page = adding("");
        let lines: Vec<String> = (0..30).map(|line| format!("row-{line}")).collect();
        page.take_paste(&format!("{{\t\u{7}{}", lines.join("\r")));
        let shown = text(&page);
        assert!(!shown.contains("row-17"), "{shown}");
        assert!(
            shown.contains("┃  row-18") && shown.contains("┃  row-29"),
            "{shown}"
        );
        assert_eq!(rows_with_a_cursor(&page), ["┃  row-29"]);
        let mut short = adding("");
        short.take_paste("{\ta\u{7}b");
        assert!(text(&short).contains("┃  {    ab"), "{}", text(&short));
    }
}
