//! The settings page's list of MCP servers, and the sheet of each one with its switch and tools.

use halter_core::policy::PolicyChange;

use super::joining::{ON_FROM_THE_NEXT_PROMPT, from_the_next_prompt, switched_at_the_next_prompt};
use super::tool_permission::tool_row;
use super::{InForce, OnReturn, Removal, Row, Sheet, Table};
use crate::additions::Addition;
use crate::listed_servers::{ListedServer, ProblemKind, ServerProblem, past_a_limit};
use crate::mcp_pages::tokens;

/// The row that opens the list.
pub(super) fn settings_row(servers: &[ListedServer], in_force: &InForce) -> Row {
    let states = servers.iter().filter_map(|server| {
        let state = if in_force.uses(&server.name) {
            "on"
        } else if in_force.is_getting(&Addition::Server(server.name.clone())) {
            "on from the next prompt"
        } else {
            match &server.problem {
                Some(problem) if server.is_on => broken(problem),
                Some(_) | None => return None,
            }
        };
        Some(format!("{} {state}", server.name))
    });
    let states: Vec<String> = states.collect();
    let value = match (servers, states.as_slice()) {
        ([], _) => "None".to_owned(),
        (_, []) => "None on".to_owned(),
        (_, states) => states.join(", "),
    };
    let mut about = vec![
        "Programs and services that give the model more tools, over the Model Context Protocol. A \
         program runs in a sandbox of its own."
            .to_owned(),
    ];
    let then = if servers.is_empty() {
        about.push("To set one up, add an [mcp.NAME] table to policy.toml.".to_owned());
        OnReturn::Nothing
    } else {
        OnReturn::Open(Sheet::Servers)
    };
    Row {
        name: "MCP servers".to_owned(),
        value,
        more: Vec::new(),
        about,
        does: "open the MCP servers".to_owned(),
        then,
        removes: None,
    }
}

/// The status of a server that is on in the policy file and can't be used, in a few words.
fn broken(problem: &ServerProblem) -> &'static str {
    match problem.kind {
        ProblemKind::NeedsReview => "needs review",
        ProblemKind::LeftOut => "can't be used",
        ProblemKind::StopsSessions => "stops new sessions",
    }
}

/// Whether the server is on in the open session, and in new ones where that differs.
fn status(server: &ListedServer, in_force: &InForce) -> &'static str {
    let here = in_force.uses(&server.name);
    let problem = server.problem.as_ref().map(|problem| problem.kind);
    if in_force.is_getting(&Addition::Server(server.name.clone())) {
        return ON_FROM_THE_NEXT_PROMPT;
    }
    match (here, server.is_on, problem) {
        (true, true, Some(ProblemKind::StopsSessions)) => "On here. Stops new sessions.",
        (false, true, Some(ProblemKind::StopsSessions)) => "Stops new sessions",
        (false, true, Some(ProblemKind::NeedsReview)) => "Needs review",
        (_, is_on, problem) => here_and_in_new_sessions(here, is_on, problem.is_none()),
    }
}

/// Whether something is on in the open session, and in new ones where that differs. It is on in
/// the policy file or off, and new sessions can use it or not.
pub(super) fn here_and_in_new_sessions(here: bool, in_file: bool, is_usable: bool) -> &'static str {
    match (here, in_file, is_usable) {
        (true, true, true) => "On",
        (true, true, false) => "On. New sessions can't use it.",
        (true, false, _) => "On. Off in new sessions.",
        (false, true, false) => "Can't be used",
        (false, true, true) => "Off here. On in new sessions.",
        (false, false, _) => "Off",
    }
}

/// Whether return on the server reviews it. A session that was set up with the server keeps the
/// version it has, so there its own sheet can still switch it.
fn is_to_review(server: &ListedServer, in_force: &InForce) -> bool {
    let kind = server.problem.as_ref().map(|problem| problem.kind);
    kind == Some(ProblemKind::NeedsReview) && !in_force.servers.contains(&server.name)
}

/// The list of servers. There is at least one.
pub(super) fn servers_table(servers: &[ListedServer], in_force: &InForce) -> Table {
    let row = |server: &ListedServer| {
        let sizes = server.offered().map(|(_, definition)| definition.bytes);
        let definitions = match (sizes.sum::<usize>(), &server.problem) {
            (0, Some(problem)) if problem.kind == ProblemKind::NeedsReview => {
                "Not reviewed yet".to_owned()
            }
            (bytes, _) => format!("{} tokens", tokens(bytes)),
        };
        let (then, does, removes) = if is_to_review(server, in_force) {
            let off = OnReturn::Change(PolicyChange::Server {
                name: server.name.clone(),
                on: false,
            });
            (
                OnReturn::ReadServer(server.name.clone()),
                format!("review {}", server.name),
                server.is_on.then(|| Removal::Unreviewed(Box::new(off))),
            )
        } else {
            (
                OnReturn::Open(Sheet::Server(server.name.clone())),
                format!("open {}", server.name),
                None,
            )
        };
        Row {
            name: server.name.clone(),
            value: status(server, in_force).to_owned(),
            more: vec![server.offered().count().to_string(), definitions],
            about: vec![standing(server, in_force)],
            does,
            then,
            removes,
        }
    };
    Table {
        headings: vec!["Server", "Status", "Tools", "Tool definitions"],
        rows: servers.iter().map(row).collect(),
    }
}

/// Why new sessions can't use the server, or what it can reach where they can.
fn standing(server: &ListedServer, in_force: &InForce) -> String {
    let name = &server.name;
    if let Some(ServerProblem { kind, reason }) = &server.problem {
        return if *kind == ProblemKind::StopsSessions && server.is_on {
            format!("No new session starts in this project while {name} is on: {reason}")
        } else if in_force.uses(name) {
            format!("New sessions can't use {name}: {reason}")
        } else {
            format!("{name} can't be used: {reason}")
        };
    }
    let listed = |names: &[String], none: &str| match names {
        [] => none.to_owned(),
        names => names.join(", "),
    };
    if let Some(host) = &server.host {
        let key = match server.credentials.as_slice() {
            [] => String::new(),
            names => format!(" and the value of {}", names.join(", ")),
        };
        return format!("{name} is at {host}. Halter sends it the arguments of each call{key}.");
    }
    format!(
        "{name} runs in its own sandbox. It can reach {} and gets {}.",
        listed(&server.hosts, "no host"),
        listed(&server.credentials, "no credential"),
    )
}

/// The sheet of one server: its switch, and its tools where the policy file lists any.
pub(super) fn server_tables(
    server: &ListedServer,
    servers: &[ListedServer],
    in_force: &InForce,
) -> Vec<Table> {
    let mut tables = vec![Table {
        headings: vec!["Setting", "Now"],
        rows: vec![switch_row(server, servers, in_force)],
    }];
    if !server.tools.is_empty() {
        let tools = server.tools.iter();
        tables.push(Table {
            headings: vec!["Tool", "Permission", "Definition"],
            rows: tools
                .map(|tool| tool_row(&server.name, tool, in_force))
                .collect(),
        });
    }
    tables
}

/// The switch of a server. Return turns it off where the open session or new ones have it, and on
/// where neither does. One that only new sessions have is turned on here first, where this session
/// can use it. One that new sessions could not use is turned on here alone.
fn switch_row(server: &ListedServer, servers: &[ListedServer], in_force: &InForce) -> Row {
    let name = &server.name;
    let here = in_force.uses(name);
    let has_it = in_force.servers.contains(name);
    let in_file = |on| {
        OnReturn::Change(PolicyChange::Server {
            name: name.clone(),
            on,
        })
    };
    let is_getting_it = in_force.is_getting(&Addition::Server(name.clone()));
    let past_a_limit = past_a_limit(servers, name);
    let can_get_it = in_force.can_get(&Addition::Server(name.clone()))
        && server.problem.is_none()
        && past_a_limit.is_none();
    let turns_on = if has_it {
        !here
    } else if can_get_it {
        !is_getting_it
    } else {
        !server.is_on
    };
    let blocked = if turns_on && !server.is_on {
        let past_a_limit = past_a_limit.map(|why| format!("{name} can't be turned on: {why}."));
        server
            .problem
            .is_some()
            .then(|| standing(server, in_force))
            .or(past_a_limit)
    } else {
        None
    };
    let (about, then) = match (&blocked, turns_on, has_it) {
        (Some(why), _, false) => (why.clone(), OnReturn::Nothing),
        (Some(_), _, true) | (None, true, true) => (
            format!(
                "Turning {name} on takes effect now and costs nothing. Its tools are still in the \
                 prompt, and Halter connects to it at the first call."
            ),
            if server.is_on || blocked.is_some() {
                OnReturn::SwitchServer(name.clone(), true)
            } else {
                in_file(true)
            },
        ),
        (None, true, false) => (
            not_here_yet(name, in_force),
            if server.is_on {
                OnReturn::SwitchServer(name.clone(), true)
            } else {
                in_file(true)
            },
        ),
        (None, false, true) => (
            format!(
                "Turning {name} off takes effect now and costs nothing. Halter refuses every \
                 call to its tools and ends its program, if it runs one. The tools stay in the \
                 prompt so the cache still hits."
            ),
            if server.is_on {
                in_file(false)
            } else {
                OnReturn::SwitchServer(name.clone(), false)
            },
        ),
        (None, false, false) => (
            format!("This session goes on without {name}, and new sessions start without it."),
            if server.is_on {
                in_file(false)
            } else {
                OnReturn::SwitchServer(name.clone(), false)
            },
        ),
    };
    let mut about = vec![about];
    if server.problem.is_some() && server.is_on {
        about.insert(0, standing(server, in_force));
    } else if has_it && let Some(why) = blocked {
        about.insert(0, format!("{why} It can be on in this session alone."));
    }
    Row {
        name: "Status".to_owned(),
        value: status(server, in_force).to_owned(),
        more: Vec::new(),
        about,
        does: format!("turn {name} {}", on_or_off(turns_on)),
        then,
        removes: None,
    }
}

pub(super) fn on_or_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// What turning on a server does that the open session runs without.
fn not_here_yet(name: &str, in_force: &InForce) -> String {
    if in_force.can_get(&Addition::Server(name.to_owned())) {
        return from_the_next_prompt(in_force.began_with(name), in_force);
    }
    if in_force.can_be_given_tools() {
        return goes_on_without(name);
    }
    format!(
        "This session runs without Halter's sandbox, so it uses no MCP server. Sessions with the \
         sandbox get the tools of {name}."
    )
}

/// What it means to the open session that another version of the server `name` was approved than
/// the one it began with, and that it can't use the old one.
pub(super) fn goes_on_without(name: &str) -> String {
    format!(
        "This session began with another version of {name}, so it goes on without it. New sessions \
         get this one."
    )
}

/// What the page says once the policy file has the server `name` on or off, and the open session
/// goes by `in_force`.
pub(super) fn saved_server(name: &str, on: bool, in_force: &InForce) -> String {
    let has_it = in_force.servers.iter().any(|server| server == name);
    saved_switch(name, on, has_it, || {
        if in_force.can_get(&Addition::Server(name.to_owned())) {
            format!("{name} is on in new sessions, and in this one from the next prompt on.")
        } else {
            not_here_yet(name, in_force)
        }
    })
}

/// What the page says once the policy file has the thing called `name` on or off. The open session
/// is switched with it where it has it, and `only_new` says how it is where it doesn't.
pub(super) fn saved_switch(
    name: &str,
    on: bool,
    has_it: bool,
    only_new: impl FnOnce() -> String,
) -> String {
    let now = match (on, has_it) {
        (true, true) => format!("{name} is on in this session and in new ones."),
        (true, false) => only_new(),
        (false, true) => format!(
            "{name} is off in this session and in new ones. Other sessions that are open keep it."
        ),
        (false, false) => format!("New sessions start without {name}."),
    };
    format!("Saved to policy.toml. {now}")
}

/// What the page says once the server `name` is switched in the open session alone, since the policy
/// file has it that way already.
pub(crate) fn server_switched_here(name: &str, on: bool, in_force: &InForce) -> String {
    if in_force.servers.iter().any(|server| server == name) {
        switched_here(name, on)
    } else {
        switched_at_the_next_prompt(name, on)
    }
}

/// What the page says once the server or the hook `name` is switched in the open session alone, since the
/// policy file has it that way already.
pub(super) fn switched_here(name: &str, on: bool) -> String {
    format!("{name} is {} in this session now.", on_or_off(on))
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::sandbox_setting::SandboxSetting;
    use halter_core::tool_word::ToolWord;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use super::super::{Asked, PolicyFile, SettingsPage};
    use super::*;
    use crate::listed_servers::{Definition, ListedTool};

    const RETURN: KeyCode = KeyCode::Enter;

    /// A made-up server that new sessions can use, with one tool that is allowed and one that the
    /// user has not seen.
    pub(crate) fn server(name: &str, is_on: bool) -> ListedServer {
        ListedServer {
            name: name.to_owned(),
            is_on,
            problem: None,
            tools: vec![
                ListedTool {
                    name: "create_issue".to_owned(),
                    word: ToolWord::Ask,
                    definition: None,
                },
                ListedTool {
                    name: "get_issue".to_owned(),
                    word: ToolWord::Read,
                    definition: Some(Definition {
                        bytes: 848,
                        description: "Get one issue.".to_owned(),
                    }),
                },
            ],
            host: None,
            hosts: vec!["api.github.com".to_owned()],
            credentials: vec!["EXAMPLE_TRACKER_TOKEN".to_owned()],
        }
    }

    /// The server with a problem that a review would put right.
    pub(crate) fn unreviewed(name: &str, is_on: bool) -> ListedServer {
        ListedServer {
            problem: Some(ServerProblem {
                kind: ProblemKind::NeedsReview,
                reason: "you have not approved it.".to_owned(),
            }),
            tools: Vec::new(),
            ..server(name, is_on)
        }
    }

    /// The server with a problem that a review would not put right.
    fn unusable(name: &str, is_on: bool) -> ListedServer {
        ListedServer {
            problem: Some(ServerProblem {
                kind: ProblemKind::LeftOut,
                reason: "policy.toml lists none of its tools.".to_owned(),
            }),
            ..server(name, is_on)
        }
    }

    /// The server without its credential, which no new session starts without.
    fn stopping(name: &str, is_on: bool) -> ListedServer {
        ListedServer {
            problem: Some(ServerProblem {
                kind: ProblemKind::StopsSessions,
                reason: "EXAMPLE_TRACKER_TOKEN is not set or empty.".to_owned(),
            }),
            ..server(name, is_on)
        }
    }

    /// A session that started with github and docs, and where the user switched docs off.
    pub(crate) fn here() -> InForce {
        InForce {
            servers: ["github", "docs"].map(str::to_owned).to_vec(),
            first_servers: ["github", "docs", "crm"].map(str::to_owned).to_vec(),
            servers_off: ["docs".to_owned()].into(),
            tools: [("github__get_issue".to_owned(), ToolWord::Read)].into(),
            ..in_force()
        }
    }

    pub(crate) fn with(servers: Vec<ListedServer>) -> PolicyFile {
        PolicyFile {
            servers,
            ..file("")
        }
    }

    /// The sheet of `server` in a session as `in_force` says.
    pub(in super::super) fn on(server: ListedServer, in_force: InForce) -> SettingsPage {
        let mut page = SettingsPage::new(with(vec![server]), in_force);
        press_all(&mut page, &[RETURN, RETURN]);
        page
    }

    /// The page's words, wherever its rows break.
    fn in_one_row(shown: &str) -> String {
        shown.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn switches(asked: &Asked, name: &str, to: bool) -> bool {
        matches!(
            asked,
            Asked::Change(_, PolicyChange::Server { name: changed, on })
                if changed == name && *on == to
        )
    }

    #[test]
    fn the_settings_name_each_server_that_is_on_or_should_be() {
        let row = |servers: &[ListedServer]| settings_row(servers, &here()).value;
        assert_eq!(row(&[]), "None");
        assert_eq!(
            row(&[server("docs", true), server("wiki", true)]),
            "None on"
        );
        assert_eq!(
            row(&[
                unusable("crm", true),
                server("docs", true),
                server("github", false),
                unreviewed("linear", true),
                unreviewed("wiki", false),
            ]),
            "crm can't be used, github on, linear needs review"
        );
        let mut page = SettingsPage::new(with(Vec::new()), here());
        let before = text(&page);
        assert!(before.contains("add an [mcp.NAME] table"), "{before}");
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert_eq!(text(&page), before, "there is nothing to open");
    }

    #[test]
    fn a_servers_status_says_what_holds_here_and_in_new_sessions() {
        for (server, words) in [
            (server("github", true), "On"),
            (server("github", false), "On. Off in new sessions."),
            (unreviewed("github", true), "On. New sessions can't use it."),
            (server("docs", true), "Off here. On in new sessions."),
            (server("docs", false), "Off"),
            (server("wiki", true), "Off here. On in new sessions."),
            (unreviewed("wiki", true), "Needs review"),
            (unusable("wiki", true), "Can't be used"),
            (stopping("wiki", true), "Stops new sessions"),
            (stopping("github", true), "On here. Stops new sessions."),
            (stopping("wiki", false), "Off"),
            (unreviewed("wiki", false), "Off"),
        ] {
            assert_eq!(status(&server, &here()), words, "{server:?}");
        }
    }

    #[test]
    fn return_turns_a_server_off_or_on_where_that_changes_something() {
        let asked = press(&mut on(server("github", true), here()), RETURN);
        assert!(switches(&asked, "github", false), "{asked:?}");
        let asked = press(&mut on(server("docs", false), here()), RETURN);
        assert!(switches(&asked, "docs", true), "{asked:?}");
        // The file has it that way already, so only the session changes.
        let asked = press(&mut on(server("github", false), here()), RETURN);
        assert_eq!(asked, Asked::SwitchServer("github".to_owned(), false));
        let asked = press(&mut on(server("docs", true), here()), RETURN);
        assert_eq!(asked, Asked::SwitchServer("docs".to_owned(), true));
        // One that can't be used can still be taken off the project.
        let asked = press(&mut on(unusable("wiki", true), here()), RETURN);
        assert!(switches(&asked, "wiki", false), "{asked:?}");
        // This session has one that new ones can't use, on or off in it.
        let asked = press(&mut on(unreviewed("github", false), here()), RETURN);
        assert_eq!(asked, Asked::SwitchServer("github".to_owned(), false));
        let asked = press(&mut on(unreviewed("docs", true), here()), RETURN);
        assert_eq!(asked, Asked::SwitchServer("docs".to_owned(), true));
        let mut page = on(unreviewed("docs", false), here());
        let shown = text(&page);
        assert!(shown.contains("you have not approved it."), "{shown}");
        assert!(shown.contains("in this session alone"), "{shown}");
        let asked = press(&mut page, RETURN);
        assert_eq!(asked, Asked::SwitchServer("docs".to_owned(), true));
    }

    #[test]
    fn a_server_that_the_session_lacks_is_turned_on_from_its_next_prompt() {
        let costly = InForce {
            uncached_once: Some("50K tokens, about $0.0070 more".to_owned()),
            ..here()
        };
        let mut page = on(server("wiki", false), costly.clone());
        let shown = in_one_row(&text(&page));
        assert!(shown.contains("from the next prompt on"), "{shown}");
        assert!(shown.contains("50K tokens, about $0.0070 more."), "{shown}");
        let asked = press(&mut page, RETURN);
        assert!(switches(&asked, "wiki", true), "{asked:?}");
        // The file has it on already.
        let asked = press(&mut on(server("wiki", true), here()), RETURN);
        assert_eq!(asked, Asked::SwitchServer("wiki".to_owned(), true));
        // The model was told of it before the session was opened again.
        let shown = in_one_row(&text(&on(server("crm", false), costly)));
        assert!(shown.contains("It costs nothing"), "{shown}");
        assert!(!shown.contains("50K tokens"), "{shown}");
    }

    #[test]
    fn a_server_that_the_session_is_about_to_get_says_so_and_is_turned_off_again() {
        let about_to = InForce {
            joining: [Addition::Server("wiki".to_owned())].into(),
            ..here()
        };
        let row = settings_row(&[server("wiki", true)], &about_to);
        assert_eq!(row.value, "wiki on from the next prompt");
        for (server, is_in_the_file) in
            [(server("wiki", true), true), (server("wiki", false), false)]
        {
            assert_eq!(status(&server, &about_to), "On from the next prompt");
            let asked = press(&mut on(server, about_to.clone()), RETURN);
            if is_in_the_file {
                assert!(switches(&asked, "wiki", false), "{asked:?}");
            } else {
                assert_eq!(asked, Asked::SwitchServer("wiki".to_owned(), false));
            }
        }
    }

    #[test]
    fn a_session_without_the_sandbox_only_has_a_server_switched_for_new_ones() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        for is_on in [true, false] {
            let mut page = on(server("wiki", is_on), outside.clone());
            let shown = text(&page);
            assert!(!shown.contains("next prompt"), "{shown}");
            let asked = press(&mut page, RETURN);
            assert!(switches(&asked, "wiki", !is_on), "{asked:?}");
        }
    }

    #[test]
    fn a_server_without_its_credential_says_that_no_new_session_starts() {
        let not_set = "EXAMPLE_TRACKER_TOKEN is not set or empty.";
        for name in ["wiki", "github"] {
            assert_eq!(
                standing(&stopping(name, true), &here()),
                format!("No new session starts in this project while {name} is on: {not_set}")
            );
        }
        assert_eq!(
            standing(&stopping("wiki", false), &here()),
            format!("wiki can't be used: {not_set}")
        );
        let row = settings_row(&[stopping("wiki", true)], &here());
        assert_eq!(row.value, "wiki stops new sessions");
    }

    #[test]
    fn a_server_at_an_address_says_what_it_is_sent() {
        let at = |credentials: &[&str]| ListedServer {
            host: Some("mcp.example.com".to_owned()),
            hosts: Vec::new(),
            credentials: credentials.iter().map(|&name| name.to_owned()).collect(),
            ..server("github", true)
        };
        let sent = "github is at mcp.example.com. Halter sends it the arguments of each call";
        assert_eq!(standing(&at(&[]), &here()), format!("{sent}."));
        assert_eq!(
            standing(&at(&["EXAMPLE_TRACKER_TOKEN"]), &here()),
            format!("{sent} and the value of EXAMPLE_TRACKER_TOKEN.")
        );
    }

    #[test]
    fn a_server_that_new_sessions_could_not_use_is_not_turned_on() {
        let mut page = on(unusable("wiki", false), here());
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        let shown = text(&page);
        let why = "wiki can't be used: policy.toml lists none of its tools.";
        assert!(shown.contains(why), "{shown}");

        let mut large = server("wiki", false);
        let definition = large.tools[1].definition.as_mut().unwrap();
        definition.bytes = 5_000;
        let mut page = on(large.clone(), here());
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        let shown = text(&page);
        assert!(shown.contains("wiki can't be turned on: "), "{shown}");
        assert!(shown.contains("wiki__get_issue 5000"), "{shown}");
        // One that is on stops new sessions, so it can be turned off.
        large.is_on = true;
        let asked = press(&mut on(large, here()), RETURN);
        assert!(switches(&asked, "wiki", false), "{asked:?}");
    }

    #[test]
    fn return_on_a_server_that_waits_for_a_review_reviews_it_and_x_turns_it_off() {
        const X: KeyCode = KeyCode::Char('x');
        let listed = |server| {
            let mut page = SettingsPage::new(with(vec![server]), here());
            press(&mut page, RETURN);
            page
        };
        let mut page = listed(unreviewed("wiki", true));
        assert_eq!(
            press(&mut page, RETURN),
            Asked::ReadServer("wiki".to_owned())
        );
        let asked = press(&mut page, X);
        assert!(switches(&asked, "wiki", false), "{asked:?}");
        let mut page = listed(unreviewed("wiki", false));
        assert_eq!(press(&mut page, X), Asked::Nothing, "it is off already");
        assert_eq!(
            press(&mut page, RETURN),
            Asked::ReadServer("wiki".to_owned())
        );
        // A review would not put these right, or the session has the server as it was.
        for server in [unusable("wiki", true), unreviewed("docs", true)] {
            let mut page = listed(server);
            assert_eq!(press(&mut page, X), Asked::Nothing);
            assert_eq!(press(&mut page, RETURN), Asked::Nothing);
            assert!(text(&page).contains("Status"), "its own sheet is open");
        }
    }

    #[test]
    fn only_a_server_that_needs_a_review_is_listed_as_not_reviewed() {
        for (server, definitions) in [
            (unreviewed("wiki", true), "Not reviewed yet"),
            (
                ListedServer {
                    tools: Vec::new(),
                    ..unusable("wiki", true)
                },
                "0 tokens",
            ),
            (server("wiki", true), "212 tokens"),
        ] {
            let table = servers_table(&[server], &here());
            assert_eq!(table.rows[0].more[1], definitions);
        }
    }

    #[test]
    fn what_the_switch_does_stays_in_sight_under_a_long_list_of_tools() {
        let mut long = unusable("wiki", false);
        long.tools = (10..30)
            .map(|number| ListedTool {
                name: format!("tool_{number}"),
                word: ToolWord::Read,
                definition: None,
            })
            .collect();
        let mut page = on(long, here());
        let in_a_window = |page: &SettingsPage, rows: usize| {
            let lines = page.lines(super::super::tests::LOOK, 80, &crate::ui::theme::DARK);
            let lines = lines.folded_into(rows);
            let in_sight = lines.lines[lines.in_sight.clone()].iter();
            in_sight.map(ToString::to_string).collect::<Vec<String>>()
        };

        let shown = in_a_window(&page, 10);
        assert_eq!(shown.len(), 10);
        assert!(shown[0].contains("Status"), "{shown:?}");
        assert!(shown[6].contains("tool_12"), "{shown:?}");
        assert_eq!(shown[7].trim(), "…");
        assert_eq!(shown[8], "");
        assert!(shown[9].contains("wiki can't be used"), "{shown:?}");
        // All of it fits, so nothing is left out.
        let whole = in_a_window(&page, 40);
        assert!(whole.iter().all(|line| line.trim() != "…"), "{whole:?}");
        assert_eq!(in_a_window(&page, whole.len()), whole);
        // The last tool has nothing between it and its words that could go.
        press_all(&mut page, &[KeyCode::Down; 20]);
        let last = in_a_window(&page, 3);
        assert!(last[0].contains("tool_29"), "{last:?}");
        assert!(last.iter().all(|line| line.trim() != "…"), "{last:?}");
    }

    #[test]
    fn a_servers_tools_are_listed_with_their_permission_and_what_the_server_says() {
        let mut page = on(server("github", true), here());
        press(&mut page, KeyCode::Down);
        let shown = text(&page);
        let row = |name: &str| {
            let row = shown.lines().find(|line| line.contains(name)).unwrap();
            row.split_whitespace()
                .skip_while(|word| *word != name)
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(row("create_issue"), "create_issue Ask Not reviewed yet");
        assert_eq!(row("get_issue"), "get_issue Always allow 212 tokens");
        assert!(shown.contains("You have not approved it"), "{shown}");
        assert_eq!(
            press(&mut page, RETURN),
            Asked::ReadServer("github".to_owned())
        );
        press(&mut page, KeyCode::Down);
        let shown = text(&page);
        assert!(
            shown.contains("github says of it: \"Get one issue.\""),
            "{shown}"
        );
        press(&mut page, RETURN);
        assert!(text(&page).contains("Permission for get_issue"));
    }

    #[test]
    fn a_server_that_left_the_file_closes_its_sheet() {
        let mut page = on(server("github", true), here());
        page.file_is(
            with(vec![server("docs", true)]),
            here(),
            None,
            super::super::tests::LOOK,
        );
        let shown = text(&page);
        assert!(shown.contains("Tool definitions"), "{shown}");
        assert!(!shown.contains("MCP server github"), "{shown}");
    }

    #[test]
    fn what_a_switch_came_to_is_said_for_this_session_and_new_ones() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        for (name, on, here, words) in [
            (
                "github",
                true,
                here(),
                "github is on in this session and in new ones.",
            ),
            (
                "github",
                false,
                here(),
                "github is off in this session and in new ones.",
            ),
            ("wiki", true, here(), "in this one from the next prompt on."),
            ("wiki", false, here(), "New sessions start without wiki."),
            ("wiki", true, outside, "it uses no MCP server"),
        ] {
            let said = saved_server(name, on, &here);
            assert!(said.starts_with("Saved to policy.toml. "), "{said}");
            assert!(said.contains(words), "{said}");
        }
        for (name, on, words) in [
            ("docs", true, "docs is on in this session now."),
            (
                "wiki",
                true,
                "wiki is on in this session from the next prompt on.",
            ),
            ("wiki", false, "wiki stays off in this session."),
        ] {
            assert_eq!(server_switched_here(name, on, &here()), words);
        }
    }
}
