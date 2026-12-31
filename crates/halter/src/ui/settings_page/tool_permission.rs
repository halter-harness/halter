//! The settings page's choice of a permission for one tool of an MCP server.

use halter_core::policy::{Policy, PolicyChange, ServerPlace, offered_tool_name};
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;

use super::{InForce, OnReturn, Question, Row, Sheet, Table, marked_as_current};
use crate::listed_servers::{ListedServer, ListedTool, ProblemKind, past_a_limit};
use crate::mcp_pages::{tokens, word};

/// What the page calls a tool's permission.
pub(super) fn permission(word: ToolWord) -> &'static str {
    match word {
        ToolWord::Ask => "Ask",
        ToolWord::Free => "Auto",
        ToolWord::Read => "Always allow",
        ToolWord::Off => "Off",
    }
}

/// The user's word on the tool in the open session, or none where the session has no such tool.
fn word_here(server: &str, tool: &str, in_force: &InForce) -> Option<ToolWord> {
    let name = offered_tool_name(server, tool);
    in_force.tools.get(&name).copied()
}

/// The row of a tool on its server's sheet.
pub(super) fn tool_row(server: &str, tool: &ListedTool, in_force: &InForce) -> Row {
    let name = &tool.name;
    let here = word_here(server, name, in_force);
    let in_file = permission(tool.word);
    let is_offered = tool.definition.is_some() && tool.word != ToolWord::Off;
    let value = match here {
        Some(word) if word != tool.word => {
            format!("{} here. {in_file} in new sessions.", permission(word))
        }
        None if is_offered && in_force.uses(server) => {
            format!("Off here. {in_file} in new sessions.")
        }
        Some(_) | None => in_file.to_owned(),
    };
    let (definition, about, does, then) = match &tool.definition {
        Some(definition) => (
            format!("{} tokens", tokens(definition.bytes)),
            format!("{server} says of it: \"{}\"", definition.description),
            format!("change the permission of {name}"),
            OnReturn::Open(Sheet::Tool(server.to_owned(), name.clone())),
        ),
        None => (
            "Not reviewed yet".to_owned(),
            "You have not approved it, so the model doesn't get it.".to_owned(),
            format!("review {server}"),
            OnReturn::ReadServer(server.to_owned()),
        ),
    };
    Row {
        name: name.clone(),
        value,
        more: vec![definition],
        about: vec![about],
        does,
        then,
        removes: None,
    }
}

/// The permissions that the tool `name` of `server` can have.
pub(super) fn choices(
    server: &ListedServer,
    name: &str,
    servers: &[ListedServer],
    in_force: &InForce,
) -> Table {
    let tool = server.tools.iter().find(|tool| tool.name == name);
    let words = [ToolWord::Ask, ToolWord::Free, ToolWord::Read, ToolWord::Off];
    let rows = tool.into_iter().flat_map(|tool| {
        words.map(|word| marked_as_current(choice(server, tool, word, servers, in_force)))
    });
    Table {
        headings: vec!["Permission", "What happens on a call", "policy.toml"],
        rows: rows.collect(),
    }
}

fn choice(
    server: &ListedServer,
    tool: &ListedTool,
    given: ToolWord,
    servers: &[ListedServer],
    in_force: &InForce,
) -> Row {
    let name = &tool.name;
    let here = word_here(&server.name, name, in_force);
    let asks_nobody = asks_nobody(in_force.when_asked);
    let what = match given {
        ToolWord::Ask if asks_nobody.is_some() => "Each call needs approval.",
        ToolWord::Ask => "Halter asks you before each call.",
        ToolWord::Free if asks_nobody.is_some() => "Needs approval once untrusted content is read.",
        ToolWord::Free => "Runs until untrusted content is read, then asks.",
        ToolWord::Read => "Runs without asking. Use it for read-only tools.",
        ToolWord::Off => "The model can't use this tool.",
    };
    let set = set(server, name, given, tool.word != given);
    let is_looser = |than: ToolWord| freedom(given) > freedom(than);
    let gets_freer = is_looser(tool.word) || here.is_some_and(is_looser);
    let then = if tool.word == given && here.is_none_or(|word| word == given) {
        OnReturn::Stay
    } else if gets_freer && runs_unasked(given, in_force.when_asked) {
        OnReturn::Open(Sheet::Question(Question::Unasked(set)))
    } else {
        set.to_do()
    };
    let mut about = match given {
        ToolWord::Free => vec![
            "Untrusted content is a web page or an MCP tool result. It can carry a prompt \
             injection, so Auto goes back to asking once the model has read some."
                .to_owned(),
        ],
        ToolWord::Off if here.is_some() => vec![
            "The tool stays in the prompt of this session so the cache still hits, and Halter \
             refuses every call to it. New sessions don't get it."
                .to_owned(),
        ],
        ToolWord::Ask | ToolWord::Read | ToolWord::Off => Vec::new(),
    };
    if let (ToolWord::Ask | ToolWord::Free, Some(instead)) = (given, asks_nobody) {
        about.insert(0, instead.to_owned());
    }
    let mut row = Row {
        name: permission(given).to_owned(),
        value: what.to_owned(),
        more: vec![word(given).to_owned()],
        about: Vec::new(),
        does: format!("set {name} to {}", permission(given)),
        then,
        removes: None,
    };
    if let Some(why) = blocked(server, name, given, servers) {
        row.then = OnReturn::Nothing;
        about = vec![format!("{name} can't be turned on: {why}.")];
    } else if !matches!(row.then, OnReturn::Stay) {
        about.push(when_it_counts(server, name, here.is_some()));
    }
    row.about = about;
    row
}

/// How much a permission lets the agent do by itself.
fn freedom(word: ToolWord) -> u8 {
    match word {
        ToolWord::Off => 0,
        ToolWord::Ask => 1,
        ToolWord::Free => 2,
        ToolWord::Read => 3,
    }
}

/// Whether a tool with this permission can run with no question where `when_asked` says who
/// answers one.
fn runs_unasked(word: ToolWord, when_asked: WhenAsked) -> bool {
    match word {
        ToolWord::Free | ToolWord::Read => true,
        ToolWord::Ask => matches!(when_asked, WhenAsked::Allow | WhenAsked::Bypass),
        ToolWord::Off => false,
    }
}

/// What the session does in place of asking the user about a tool's call, where it asks nobody.
/// The reviewer model judges commands alone, so the user answers for it.
fn asks_nobody(when_asked: WhenAsked) -> Option<&'static str> {
    match when_asked {
        WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Review => None,
        WhenAsked::Allow => Some(
            "This session allows every call that needs approval, so such a call runs without a \
             question.",
        ),
        WhenAsked::Bypass => {
            Some("This session is in bypass mode, so such a call runs without a question.")
        }
        WhenAsked::Refuse => Some(
            "This session refuses every call that needs approval, so such a call never runs and \
             you aren't asked.",
        ),
    }
}

fn when_it_counts(server: &ListedServer, name: &str, is_here: bool) -> String {
    let waits = server.problem.as_ref().map(|problem| problem.kind);
    let server = &server.name;
    if !is_here && waits == Some(ProblemKind::NeedsReview) {
        format!("It counts once you approve {server}, in every project that uses it.")
    } else if is_here {
        format!(
            "It counts from the next call in this session, and in new sessions of every project \
             that uses {server}."
        )
    } else {
        format!(
            "This session runs without {name}, so it counts in new sessions only, in every \
             project that uses {server}."
        )
    }
}

/// Why new sessions would not start with the tool turned on, where it is off and that would make
/// the tools of the servers take too much of every request.
fn blocked(
    server: &ListedServer,
    name: &str,
    given: ToolWord,
    servers: &[ListedServer],
) -> Option<String> {
    let mut with_it = servers.to_vec();
    let listed = with_it.iter_mut().find(|listed| listed.name == server.name);
    let tool = listed?.tools.iter_mut().find(|tool| tool.name == name)?;
    if !server.is_on || tool.word != ToolWord::Off || given == ToolWord::Off {
        return None;
    }
    tool.word = given;
    past_a_limit(&with_it, &server.name)
}

/// A permission that a tool gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SetTool {
    server: String,
    tool: String,
    word: ToolWord,
    /// Whether the policy file gives it another one so far, and not only the open session.
    in_file: bool,
}

fn set(server: &ListedServer, tool: &str, word: ToolWord, in_file: bool) -> SetTool {
    SetTool {
        server: server.name.clone(),
        tool: tool.to_owned(),
        word,
        in_file,
    }
}

impl SetTool {
    /// What Return does to set it.
    pub(super) fn to_do(&self) -> OnReturn {
        if self.in_file {
            OnReturn::Change(PolicyChange::Tool {
                server: self.server.clone(),
                tool: self.tool.clone(),
                word: self.word,
            })
        } else {
            OnReturn::SetToolHere(offered_tool_name(&self.server, &self.tool), self.word)
        }
    }

    /// The question before it.
    pub(super) fn title(&self) -> String {
        format!("Set {} to {}?", self.tool, permission(self.word))
    }

    /// What a yes to it makes possible.
    pub(super) fn words(&self, policy: &Policy, in_force: &InForce) -> String {
        let SetTool { server, tool, .. } = self;
        let always =
            runs_unasked(ToolWord::Ask, in_force.when_asked) || self.word == ToolWord::Read;
        let runs = if always {
            format!(
                "The model can then call {tool} without asking you, also after it has read a web \
                 page or a tool result that carries a prompt injection."
            )
        } else {
            format!(
                "The model can then call {tool} without asking you, until the session has read a \
                 web page or an MCP tool result."
            )
        };
        let settings = policy.extensions.servers.get(server);
        match settings.map(|settings| &settings.place) {
            Some(ServerPlace::Local(local)) if !local.hosts.is_empty() => {
                format!("{runs} {server} can reach {}.", local.hosts.join(", "))
            }
            Some(ServerPlace::Hosted { url, .. }) => format!(
                "{runs} The arguments of each call go to {}, and Halter can't see or limit what \
                 {server} does with them.",
                url.host_str().unwrap_or_default()
            ),
            Some(ServerPlace::GitHub { .. }) => format!("{runs} The arguments go to GitHub."),
            Some(ServerPlace::Local(_)) | None => runs,
        }
    }

    /// What `y` does.
    pub(super) fn yes(&self) -> String {
        format!("set it to {}", permission(self.word))
    }
}

/// What the page says once the policy file has the tool with this permission, and the open
/// session goes by `in_force`.
pub(super) fn saved_tool(server: &str, tool: &str, word: ToolWord, in_force: &InForce) -> String {
    let set = format!("{tool} is set to {}", permission(word));
    if word_here(server, tool, in_force).is_some() {
        format!("Saved to policy.toml. {set} in this session and in new ones.")
    } else {
        format!("Saved to policy.toml. {set} in new sessions.")
    }
}

/// What the page says once the tool that the model calls by `name` has this permission in the
/// open session alone, since the policy file has it that way already.
pub(crate) fn set_here(name: &str, word: ToolWord) -> String {
    format!("{name} is set to {} in this session now.", permission(word))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ratatui::crossterm::event::KeyCode;

    use super::super::servers::tests::{here, on, server, with};
    use super::super::tests::{LOOK, file, press, press_all, text};
    use super::super::{Asked, SettingsPage};
    use super::*;

    const RETURN: KeyCode = KeyCode::Enter;
    const ORDER: [ToolWord; 4] = [ToolWord::Ask, ToolWord::Free, ToolWord::Read, ToolWord::Off];

    /// GitHub's `get_issue` with one permission in the policy file and one in the open session.
    fn get_issue(in_file: ToolWord, in_session: Option<ToolWord>) -> (ListedServer, InForce) {
        let mut listed = server("github", true);
        listed.tools[1].word = in_file;
        let given = in_session.map(|word| ("github__get_issue".to_owned(), word));
        let in_force = InForce {
            tools: given.into_iter().collect(),
            ..here()
        };
        (listed, in_force)
    }

    /// The sheet with the permissions of `get_issue`, on the one that is `chosen`.
    fn sheet(in_file: ToolWord, in_session: Option<ToolWord>, chosen: ToolWord) -> SettingsPage {
        let (listed, in_force) = get_issue(in_file, in_session);
        let mut page = on(listed, in_force);
        press_all(&mut page, &[KeyCode::Down, KeyCode::Down, RETURN]);
        press_all(&mut page, &[KeyCode::Up; 3]);
        for word in ORDER {
            if word == chosen {
                break;
            }
            press(&mut page, KeyCode::Down);
        }
        page
    }

    fn saves(asked: &Asked, given: ToolWord) -> bool {
        matches!(
            asked,
            Asked::Change(_, PolicyChange::Tool { server, tool, word })
                if server == "github" && tool == "get_issue" && *word == given
        )
    }

    #[test]
    fn a_tools_row_says_what_holds_here_and_in_new_sessions() {
        let value = |in_file, in_session| {
            let (listed, in_force) = get_issue(in_file, in_session);
            tool_row("github", &listed.tools[1], &in_force).value
        };
        assert_eq!(value(ToolWord::Read, Some(ToolWord::Read)), "Always allow");
        assert_eq!(
            value(ToolWord::Free, Some(ToolWord::Ask)),
            "Ask here. Auto in new sessions."
        );
        assert_eq!(value(ToolWord::Ask, None), "Off here. Ask in new sessions.");
        assert_eq!(value(ToolWord::Off, None), "Off");
        // The whole server is off here, which its status says.
        let (listed, mut in_force) = get_issue(ToolWord::Ask, None);
        in_force.servers_off = BTreeSet::from(["github".to_owned()]);
        assert_eq!(tool_row("github", &listed.tools[1], &in_force).value, "Ask");
    }

    #[test]
    fn a_permission_that_runs_more_calls_unasked_needs_a_y_and_no_other_does() {
        let sets = |from: ToolWord, to: ToolWord| {
            let mut page = sheet(from, Some(from), to);
            let asked = press(&mut page, RETURN);
            (page, asked)
        };
        for (from, to) in [
            (ToolWord::Off, ToolWord::Ask),
            (ToolWord::Read, ToolWord::Free),
            (ToolWord::Read, ToolWord::Ask),
            (ToolWord::Free, ToolWord::Ask),
            (ToolWord::Ask, ToolWord::Off),
        ] {
            let (_, asked) = sets(from, to);
            assert!(saves(&asked, to), "{from:?} {to:?}: {asked:?}");
        }
        for (from, to, title) in [
            (ToolWord::Off, ToolWord::Free, "Set get_issue to Auto?"),
            (ToolWord::Ask, ToolWord::Free, "Set get_issue to Auto?"),
            (
                ToolWord::Ask,
                ToolWord::Read,
                "Set get_issue to Always allow?",
            ),
            (
                ToolWord::Free,
                ToolWord::Read,
                "Set get_issue to Always allow?",
            ),
        ] {
            let (mut page, asked) = sets(from, to);
            assert_eq!(asked, Asked::Nothing);
            let shown = text(&page);
            assert!(shown.contains(title), "{shown}");
            assert_eq!(press(&mut page, RETURN), Asked::Nothing);
            let asked = press(&mut page, KeyCode::Char('y'));
            assert!(saves(&asked, to), "{from:?} {to:?}: {asked:?}");
            assert!(text(&page).contains("Permission for get_issue"));
        }
        // It holds in both places already.
        let (mut page, asked) = sets(ToolWord::Ask, ToolWord::Ask);
        assert_eq!(asked, Asked::Nothing);
        assert!(text(&page).contains("This is the current setting."));
        assert_eq!(press(&mut page, KeyCode::Char('y')), Asked::Nothing);
    }

    #[test]
    fn a_permission_that_the_file_has_already_changes_the_open_session_alone() {
        let name = "github__get_issue".to_owned();
        let mut page = sheet(ToolWord::Ask, Some(ToolWord::Read), ToolWord::Ask);
        assert_eq!(
            press(&mut page, RETURN),
            Asked::SetToolHere(name.clone(), ToolWord::Ask)
        );
        // It runs fewer calls unasked here than the word that holds now, and as many as in the file.
        let mut page = sheet(ToolWord::Free, Some(ToolWord::Read), ToolWord::Free);
        assert_eq!(
            press(&mut page, RETURN),
            Asked::SetToolHere(name.clone(), ToolWord::Free)
        );
        let mut page = sheet(ToolWord::Read, Some(ToolWord::Ask), ToolWord::Read);
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert_eq!(
            press(&mut page, KeyCode::Char('y')),
            Asked::SetToolHere(name, ToolWord::Read)
        );
        // It runs more calls unasked in new sessions, though not in this one.
        let mut page = sheet(ToolWord::Ask, Some(ToolWord::Read), ToolWord::Free);
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(text(&page).contains("Set get_issue to Auto?"));
    }

    #[test]
    fn the_words_under_a_choice_say_where_it_counts_and_what_it_means() {
        let shown = text(&sheet(ToolWord::Ask, Some(ToolWord::Ask), ToolWord::Free));
        assert!(
            shown.contains("a web page or an MCP tool result"),
            "{shown}"
        );
        assert!(
            shown.contains("from the next call in this session"),
            "{shown}"
        );
        assert!(shown.contains("every project"), "{shown}");
        let shown = text(&sheet(ToolWord::Ask, Some(ToolWord::Ask), ToolWord::Off));
        assert!(shown.contains("the cache still hits"), "{shown}");
        let shown = text(&sheet(ToolWord::Ask, None, ToolWord::Off));
        assert!(!shown.contains("the cache still hits"), "{shown}");
        assert!(
            shown.contains("This session runs without get_issue"),
            "{shown}"
        );
    }

    #[test]
    fn a_session_that_asks_nobody_says_what_it_does_with_a_call_instead() {
        let on_off = |when_asked, word| {
            let (listed, mut in_force) = get_issue(ToolWord::Off, Some(ToolWord::Off));
            in_force.when_asked = when_asked;
            choice(&listed, &listed.tools[1], word, &[], &in_force)
        };
        for (when_asked, words) in [
            (WhenAsked::Allow, "runs without a question."),
            (WhenAsked::Bypass, "runs without a question."),
            (WhenAsked::Refuse, "never runs and you aren't asked."),
        ] {
            for word in [ToolWord::Ask, ToolWord::Free] {
                let row = on_off(when_asked, word);
                assert!(row.value.contains("eeds approval"), "{}", row.value);
                assert!(row.about[0].ends_with(words), "{:?}", row.about);
            }
            let row = on_off(when_asked, ToolWord::Read);
            assert!(row.about.iter().all(|about| !about.contains("approval")));
        }
        let row = on_off(WhenAsked::Review, ToolWord::Ask);
        assert_eq!(row.value, "Halter asks you before each call.");
        assert!(matches!(row.then, OnReturn::Change(_)));
        // Where every call is allowed, a tool that is on runs with no question.
        let row = on_off(WhenAsked::Allow, ToolWord::Ask);
        assert!(matches!(row.then, OnReturn::Open(Sheet::Question(_))));
    }

    #[test]
    fn a_question_names_the_hosts_that_a_call_can_reach() {
        let policy = |hosts: &str| {
            let text = format!(
                "[mcp.github]\ncommand = [\"/opt/github\"]\ntools = [\"get_issue\"]\n{hosts}"
            );
            file(&text).policy.unwrap()
        };
        let read = SetTool {
            server: "github".to_owned(),
            tool: "get_issue".to_owned(),
            word: ToolWord::Read,
            in_file: true,
        };
        let auto = SetTool {
            word: ToolWord::Free,
            ..read.clone()
        };
        let with_a_host = policy("hosts = [\"api.github.com\"]\n");
        let words = read.words(&with_a_host, &here());
        assert!(words.contains("carries a prompt injection"), "{words}");
        assert!(
            words.ends_with(" github can reach api.github.com."),
            "{words}"
        );
        let words = auto.words(&policy(""), &here());
        assert!(words.contains("until the session has read"), "{words}");
        assert!(!words.contains("can reach"), "{words}");
        let allows_all = InForce {
            when_asked: WhenAsked::Allow,
            ..here()
        };
        let words = auto.words(&policy(""), &allows_all);
        assert!(words.contains("carries a prompt injection"), "{words}");
        let table = "[mcp.github]\nurl = \"https://mcp.example.com/a\"\ntools = [\"get_issue\"]\n";
        let words = read.words(&file(table).policy.unwrap(), &here());
        let goes_to = " The arguments of each call go to mcp.example.com, and Halter can't see or \
                       limit what github does with them.";
        assert!(words.ends_with(goes_to), "{words}");
    }

    #[test]
    fn a_tool_that_would_take_too_much_of_every_request_is_not_turned_on() {
        let large = |is_on| {
            let (mut listed, in_force) = get_issue(ToolWord::Off, None);
            listed.is_on = is_on;
            listed.tools[1].definition.as_mut().unwrap().bytes = 5_000;
            (listed, in_force)
        };
        let on_ask = |(listed, in_force)| {
            let mut page = on(listed, in_force);
            press_all(&mut page, &[KeyCode::Down, KeyCode::Down, RETURN]);
            press_all(&mut page, &[KeyCode::Up; 3]);
            page
        };
        let mut page = on_ask(large(true));
        let shown = text(&page);
        assert!(shown.contains("get_issue can't be turned on: "), "{shown}");
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        // A server that is off takes no room yet, and turning it on looks at all its tools.
        assert!(saves(
            &press(&mut on_ask(large(false)), RETURN),
            ToolWord::Ask
        ));
        // One that is on already can be made stricter, whatever it takes.
        let (mut listed, in_force) = large(true);
        listed.tools[1].word = ToolWord::Read;
        assert!(saves(
            &press(&mut on_ask((listed, in_force)), RETURN),
            ToolWord::Ask
        ));
    }

    #[test]
    fn a_tool_that_left_the_file_closes_its_sheet() {
        let mut page = sheet(ToolWord::Ask, Some(ToolWord::Ask), ToolWord::Ask);
        let mut listed = server("github", true);
        page.file_is(with(vec![listed.clone()]), here(), None, LOOK);
        assert!(text(&page).contains("Permission for get_issue"));
        listed.tools.pop();
        page.file_is(with(vec![listed]), here(), None, LOOK);
        assert!(text(&page).contains("MCP server github"));
    }

    #[test]
    fn what_a_new_permission_came_to_is_said_for_this_session_and_new_ones() {
        let said = |in_session| {
            let (_, in_force) = get_issue(ToolWord::Free, in_session);
            saved_tool("github", "get_issue", ToolWord::Free, &in_force)
        };
        assert_eq!(
            said(Some(ToolWord::Free)),
            "Saved to policy.toml. get_issue is set to Auto in this session and in new ones."
        );
        assert_eq!(
            said(None),
            "Saved to policy.toml. get_issue is set to Auto in new sessions."
        );
        assert_eq!(
            set_here("github__get_issue", ToolWord::Ask),
            "github__get_issue is set to Ask in this session now."
        );
    }
}
