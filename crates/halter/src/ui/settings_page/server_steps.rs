//! The settings page's two steps in the review of an MCP server: what it is, and once it was started,
//! which tools it has.

use std::collections::{BTreeMap, BTreeSet};

use halter_core::tool_word::ToolWord;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::joining::from_the_next_prompt;
use super::servers::goes_on_without;
use super::tool_permission::permission;
use super::{InForce, OnReturn, Row, Sheet, Table, paragraph};
use crate::additions::Addition;
use crate::listed_servers::{Definition, ListedServer, past_a_limit};
use crate::mcp_pages::{first_line, tokens};
use crate::server_review::{OfferedTool, OfferingServer, ReadServer};
use crate::ui::item_lines::{TEXT_START, display_width};
use crate::ui::step_lines::cut;
use crate::ui::theme::Theme;

/// The columns between the start of a label and what it stands for.
const LABEL: usize = 17;

/// The most columns the server's description of a tool takes in the table.
const LONGEST_DESCRIPTION: usize = 60;

pub(super) fn first_title(server: &ReadServer) -> String {
    format!("Review MCP server {}, step 1 of 2", server.name)
}

pub(super) fn second_title(server: &OfferingServer) -> String {
    format!("Review MCP server {}, step 2 of 2", server.read.name)
}

pub(super) fn while_it_starts(name: &str) -> String {
    format!("Halter asks {name} for its tools. This can take up to a minute.")
}

/// What the server is, one fact to a row. A long one goes on under its start.
pub(super) fn facts(server: &ReadServer, room: usize, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (label, fact) in &server.facts {
        let beside = room.saturating_sub(LABEL).max(1);
        for (index, line) in paragraph(fact, beside, theme.text).into_iter().enumerate() {
            let label = if index == 0 { label } else { "" };
            let after = " ".repeat(LABEL.saturating_sub(display_width(label)));
            let mut whole = vec![
                Span::raw(" ".repeat(TEXT_START)),
                Span::styled(label.to_owned(), Style::new().fg(theme.faint)),
                Span::raw(after),
            ];
            // The paragraph starts at the page's margin, which the label takes here.
            whole.extend(line.spans.into_iter().skip(1));
            lines.push(Line::from(whole));
        }
    }
    lines
}

/// The words that the policy file gives the tools of the server `name`.
fn words(servers: &[ListedServer], name: &str) -> BTreeMap<String, ToolWord> {
    let listed = servers.iter().find(|listed| listed.name == name);
    let tools = listed.into_iter().flat_map(|listed| &listed.tools);
    tools.map(|tool| (tool.name.clone(), tool.word)).collect()
}

/// The tools of the server that the policy file has, each with its permission there.
pub(super) fn tools_table(server: &OfferingServer, servers: &[ListedServer]) -> Table {
    let name = &server.read.name;
    let words = words(servers, name);
    let row = |tool: &OfferedTool| {
        let word = words.get(&tool.name)?;
        let changed = if tool.has_changed { ", changed" } else { "" };
        let description = first_line(&tool.now.description);
        Some(Row {
            name: tool.name.clone(),
            value: permission(*word).to_owned(),
            more: vec![
                format!("{} tokens{changed}", tokens(tool.bytes)),
                cut(&description, LONGEST_DESCRIPTION),
            ],
            // The page says what a yes to the server means, whichever tool is chosen.
            about: Vec::new(),
            does: format!("change the permission of {}", tool.name),
            then: OnReturn::Open(Sheet::Tool(name.clone(), tool.name.clone())),
            removes: None,
        })
    };
    let rows: Vec<Row> = server.tools.iter().filter_map(row).collect();
    let headings = [
        "Tool",
        "Permission",
        "Definition",
        "Description from the server",
    ];
    Table {
        headings: if rows.is_empty() {
            Vec::new()
        } else {
            headings.to_vec()
        },
        rows,
    }
}

/// What approving the server comes to, or why it can't be approved like this.
pub(super) fn what_a_yes_means(
    server: &OfferingServer,
    servers: &[ListedServer],
    in_force: &InForce,
) -> Vec<String> {
    let name = &server.read.name;
    let mut said = match why_not(server, servers) {
        Some(why) => vec![why],
        None => vec![
            format!(
                "Approving pins the files and the tool definitions by SHA-256. If one changes, \
                 {name} stays off until you review it again."
            ),
            if in_force.has(&Addition::Server(name.clone())) {
                format!(
                    "This session keeps the version of {name} that it was set up with. New \
                     sessions get this one."
                )
            } else if in_force.can_be_given_tools() && in_force.began_with(name) {
                goes_on_without(name)
            } else if in_force.can_be_given_tools() {
                from_the_next_prompt(false, in_force)
            } else {
                "This session runs without Halter's sandbox, so it uses no MCP server. Sessions \
                 with the sandbox get these tools."
                    .to_owned()
            },
        ],
    };
    said.extend(server.notes.iter().cloned());
    said
}

/// Why the server can't be approved with the permissions that the policy file gives its tools.
fn why_not(server: &OfferingServer, servers: &[ListedServer]) -> Option<String> {
    let name = &server.read.name;
    let words = words(servers, name);
    if words.keys().any(|tool| !server.named.contains(tool)) {
        return Some(format!(
            "policy.toml names a tool of {name} that it didn't name when this review began. Review \
             {name} again to see that one too."
        ));
    }
    if server.tools.is_empty() {
        return Some(format!(
            "There is nothing to approve yet: {name} has none of the tools that policy.toml names, \
             so the model would get none. Add those that you want to the table [mcp.{name}], then \
             review {name} again."
        ));
    }
    if server.on(&words).next().is_none() {
        return Some(format!(
            "The model gets no tool of {name} like this. Give a tool another permission than Off \
             first."
        ));
    }
    let mut once_approved = servers.to_vec();
    for listed in once_approved.iter_mut().filter(|it| it.name == *name) {
        listed.problem = None;
        for tool in &mut listed.tools {
            let offered = server
                .tools
                .iter()
                .find(|offered| offered.name == tool.name);
            tool.definition = offered.map(|offered| Definition {
                bytes: offered.bytes,
                description: String::new(),
            });
        }
    }
    let why = past_a_limit(&once_approved, name)?;
    Some(format!("You can't approve these tools yet: {why}."))
}

/// A server with the tools that a yes to it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApprovedServer {
    pub(crate) server: OfferingServer,
    pub(crate) tools: BTreeSet<String>,
}

/// What a yes to the server covers, where it can be approved with the permissions that the policy
/// file gives its tools.
pub(super) fn approved(
    server: &OfferingServer,
    servers: &[ListedServer],
) -> Option<ApprovedServer> {
    if why_not(server, servers).is_some() {
        return None;
    }
    let words = words(servers, &server.read.name);
    let on = server.on(&words).map(|tool| tool.name.clone());
    Some(ApprovedServer {
        tools: on.collect(),
        server: server.clone(),
    })
}

/// What a yes to starting the server with its credentials means, which did not list its tools
/// without them for the reason `why`.
pub(super) fn what_credentials_mean(server: &ReadServer, why: &str) -> String {
    format!(
        "{} did not list its tools without its credentials. {why} Halter can start it again with \
         {}. It still gets no network and no access to your project, so it can't send them \
         anywhere.",
        server.name,
        server.credentials(),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::sandbox_setting::SandboxSetting;
    use ratatui::crossterm::event::KeyCode;

    use super::super::servers::tests::{here, unreviewed, with};
    use super::super::tests::{LOOK, at, press, press_all, text};
    use super::super::{Asked, SettingsPage};
    use super::*;
    use crate::listed_servers::ListedTool;
    use crate::server_review::Started;
    use crate::server_review::tests::{offering, read_server, tool};
    use crate::ui::theme::DARK;

    const RETURN: KeyCode = KeyCode::Enter;
    const Y: KeyCode = KeyCode::Char('y');
    const C: KeyCode = KeyCode::Char('c');
    const D: KeyCode = KeyCode::Char('d');

    /// The made-up server in the policy file, with these permissions for its tools.
    pub(crate) fn tracker(words: &[(&str, ToolWord)]) -> ListedServer {
        let tools = words.iter().map(|(name, word)| ListedTool {
            name: (*name).to_owned(),
            word: *word,
            definition: None,
        });
        ListedServer {
            tools: tools.collect(),
            ..unreviewed("tracker", true)
        }
    }

    /// What it lists: one tool as the user approved it and one that has changed.
    pub(crate) fn two_tools() -> OfferingServer {
        let changed = OfferedTool {
            has_changed: true,
            ..tool(
                "erase",
                1_200,
                "Erase an issue for good.\nThere is no way back.",
            )
        };
        offering(vec![changed, tool("look", 848, "Look at an issue.")])
    }

    /// The list of servers, with the tracker in it.
    fn on_the_list(words: &[(&str, ToolWord)], in_force: InForce) -> SettingsPage {
        let mut page = SettingsPage::new(with(vec![tracker(words)]), in_force);
        press(&mut page, RETURN);
        page
    }

    /// The second step for `server`, whose tools have these permissions.
    fn second_step(
        server: OfferingServer,
        words: &[(&str, ToolWord)],
        in_force: InForce,
    ) -> SettingsPage {
        let mut page = on_the_list(words, in_force);
        page.show_started(Started::Offers(Box::new(server)));
        page
    }

    const LOOK_ALONE: [(&str, ToolWord); 2] = [("erase", ToolWord::Off), ("look", ToolWord::Read)];

    /// The page's words, wherever its rows break.
    fn flat(page: &SettingsPage) -> String {
        text(page).split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_yes_to_the_first_step_starts_the_server_without_its_credentials() {
        let mut page = on_the_list(&LOOK_ALONE, here());
        page.show_server(read_server());
        assert!(flat(&page).contains("Review MCP server tracker, step 1 of 2"));
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert_eq!(
            press(&mut page, D),
            Asked::ShowInFull("all of tracker".to_owned())
        );
        assert_eq!(press(&mut page, C), Asked::Nothing);
        assert_eq!(
            press(&mut page, Y),
            Asked::StartServer(Box::new(read_server()), false)
        );
        assert!(text(&page).contains("Tool definitions"), "back on the list");
    }

    #[test]
    fn a_yes_to_a_step_counts_only_once_all_of_it_was_there_to_read() {
        let mut first = on_the_list(&LOOK_ALONE, here());
        first.show_server(read_server());
        let second = second_step(two_tools(), &LOOK_ALONE, here());
        for (mut page, wait) in [(first, 500), (second, 1_000)] {
            page.drawn_at(at(0), false);
            for early in [Y, C] {
                let taken = page.takes_key_at(early, at(100));
                assert!(!taken, "it was in sight too short");
            }
            assert!(page.takes_key_at(D, at(100)));
            page.drawn_at(at(200), false);
            assert!(page.takes_key_at(Y, at(200 + wait)));
            let before = text(&page);
            assert_eq!(page.take_key(Y, LOOK), Asked::NotRead);
            assert_eq!(text(&page), before, "the step is still there");
            page.was_read();
            let asked = page.take_key(Y, LOOK);
            assert!(
                matches!(asked, Asked::StartServer(..) | Asked::ApproveServer(_)),
                "{asked:?}"
            );
        }
    }

    #[test]
    fn a_yes_to_the_second_step_covers_the_tools_that_the_model_gets() {
        let mut page = second_step(two_tools(), &LOOK_ALONE, here());
        let shown = flat(&page);
        for wanted in [
            "step 2 of 2",
            "erase Off 300 tokens, changed Erase an issue for good.",
            "look Always allow 212 tokens Look at an issue.",
            "This session gets it from the next prompt on",
        ] {
            assert!(shown.contains(wanted), "{wanted}: {shown}");
        }
        assert_eq!(
            press(&mut page, D),
            Asked::ShowInFull("all of its tools".to_owned())
        );
        assert_eq!(press(&mut page, C), Asked::Nothing, "it had all it needs");
        assert_eq!(
            press(&mut page, Y),
            Asked::ApproveServer(Box::new(ApprovedServer {
                server: two_tools(),
                tools: ["look".to_owned()].into(),
            }))
        );
    }

    #[test]
    fn a_tools_permission_can_be_changed_before_the_yes() {
        let mut page = second_step(two_tools(), &LOOK_ALONE, here());
        press(&mut page, RETURN);
        let shown = flat(&page);
        assert!(shown.contains("Permission for erase"), "{shown}");
        press(&mut page, KeyCode::Up);
        let shown = flat(&page);
        let counts = "It counts once you approve tracker, in every project that uses it.";
        assert!(shown.contains(counts), "{shown}");
        // The file has it as Ask now, and the review goes on with that.
        let words = [("erase", ToolWord::Ask), ("look", ToolWord::Read)];
        page.file_is(with(vec![tracker(&words)]), here(), None, LOOK);
        press(&mut page, KeyCode::Esc);
        let Asked::ApproveServer(approved) = press(&mut page, Y) else {
            panic!("the review goes on");
        };
        assert_eq!(approved.tools, ["erase", "look"].map(str::to_owned).into());
    }

    #[test]
    fn tools_that_no_session_could_use_can_t_be_approved() {
        let all_off = LOOK_ALONE.map(|(name, _)| (name, ToolWord::Off));
        let mut large = offering(vec![tool("look", 5_000, "Look at an issue.")]);
        large.named = two_tools().named;
        let mut without = offering(Vec::new());
        without.named = ["post".to_owned()].into();
        let another = [LOOK_ALONE[0], LOOK_ALONE[1], ("post", ToolWord::Ask)];
        for (server, words, why) in [
            (
                two_tools(),
                &all_off[..],
                "The model gets no tool of tracker",
            ),
            (
                two_tools(),
                &another[..],
                "policy.toml names a tool of tracker that it didn't name when this review began.",
            ),
            (
                without,
                &another[2..],
                "There is nothing to approve yet: tracker has none of the tools",
            ),
            (
                large,
                &LOOK_ALONE[..],
                "You can't approve these tools yet: ",
            ),
        ] {
            let mut page = second_step(server, words, here());
            let shown = flat(&page);
            assert!(shown.contains(why), "{shown}");
            assert_eq!(press(&mut page, Y), Asked::Nothing);
            assert!(flat(&page).contains("step 2 of 2"), "it stays there");
        }
    }

    #[test]
    fn a_server_that_ran_without_its_credentials_can_be_started_with_them() {
        let mut lacks = two_tools();
        lacks.lacks_credentials = true;
        let with_them = Asked::StartServer(Box::new(read_server()), true);
        let mut page = second_step(lacks, &LOOK_ALONE, here());
        assert_eq!(press(&mut page, C), with_them);

        let why = "It stopped, and the last of its output is \"no key\".".to_owned();
        page.show_started(Started::WantsCredentials(Box::new(read_server()), why));
        let shown = flat(&page);
        for wanted in [
            "Start tracker with its credentials?",
            "the last of its output is \"no key\". Halter can start it again with \
             EXAMPLE_TRACKER_TOKEN.",
        ] {
            assert!(shown.contains(wanted), "{wanted}: {shown}");
        }
        assert_eq!(press(&mut page, Y), with_them);
    }

    #[test]
    fn a_review_ends_when_the_user_leaves_it_or_the_server_left_the_file() {
        let mut first = on_the_list(&LOOK_ALONE, here());
        first.show_server(read_server());
        let second = second_step(two_tools(), &LOOK_ALONE, here());
        for page in [first, second] {
            let mut left = page.clone();
            assert_eq!(left.escape(), "leave it off");
            assert_eq!(press_all(&mut left, &[KeyCode::Esc]), Asked::Nothing);
            assert!(text(&left).contains("Tool definitions"));
            let mut gone = page;
            gone.file_is(with(vec![unreviewed("docs", true)]), here(), None, LOOK);
            assert!(text(&gone).contains("Tool definitions"));
        }
    }

    #[test]
    fn a_held_down_yes_to_one_step_is_no_yes_to_the_next() {
        let mut offers = second_step(two_tools(), &LOOK_ALONE, here());
        let mut asks = on_the_list(&LOOK_ALONE, here());
        let why = "It stopped.".to_owned();
        asks.show_started(Started::WantsCredentials(Box::new(read_server()), why));
        for page in [&mut offers, &mut asks] {
            for time in (0..3_000).step_by(700) {
                page.drawn_at(at(time), true);
                assert!(!page.takes_key_at(Y, at(time + 600)), "it repeats");
            }
            page.drawn_at(at(4_000), true);
            assert!(page.takes_key_at(Y, at(5_000)));
        }
    }

    #[test]
    fn a_yes_in_a_window_that_cuts_a_column_needs_all_of_it_shown() {
        let page = second_step(two_tools(), &LOOK_ALONE, here());
        let counts = |width| page.lines(LOOK, width, &DARK).has_a_yes_in(1_000);
        assert!(counts(80));
        assert!(!counts(40), "what the server says of its tools is cut off");
        let mut first = on_the_list(&LOOK_ALONE, here());
        first.show_server(read_server());
        assert!(first.lines(LOOK, 40, &DARK).has_a_yes_in(1_000));
    }

    #[test]
    fn a_column_counts_as_shown_from_20_columns_on() {
        let page = second_step(two_tools(), &LOOK_ALONE, here());
        let counts = |width| page.lines(LOOK, width, &DARK).has_a_yes_in(1_000);
        let least = (20..100).find(|&width| counts(width)).unwrap();
        let shown = page.lines(LOOK, least, &DARK).lines;
        let headings = shown.iter().map(ToString::to_string);
        let mut headings = headings.filter(|line| line.contains("Description"));
        let start = headings.next().unwrap().find("Description").unwrap();
        assert_eq!(least - start, 20 + crate::ui::item_lines::MARGIN);
    }

    #[test]
    fn a_yes_to_the_second_step_needs_its_tools_and_all_below_them_in_sight() {
        let page = second_step(two_tools(), &LOOK_ALONE, here());
        let lines = page.lines(LOOK, 80, &DARK);
        let is_heading = |line: &Line<'_>| line.to_string().contains("Description");
        let heading = lines.lines.iter().position(is_heading).unwrap();
        let needed = lines.lines.len() - heading;
        assert!(lines.has_a_yes_in(needed));
        assert!(!lines.has_a_yes_in(needed - 1));
    }

    #[test]
    fn e_opens_the_policy_file_from_each_step() {
        let mut first = on_the_list(&LOOK_ALONE, here());
        first.show_server(read_server());
        for mut page in [first, second_step(two_tools(), &LOOK_ALONE, here())] {
            assert_eq!(press(&mut page, KeyCode::Char('e')), Asked::OpenFile(None));
        }
    }

    #[test]
    fn the_wait_for_a_server_is_over_once_the_page_takes_in_the_file_again() {
        let mut page = on_the_list(&LOOK_ALONE, here());
        page.show_starting("tracker");
        assert!(!text(&page).contains("Tool definitions"));
        page.file_is(with(vec![tracker(&LOOK_ALONE)]), here(), None, LOOK);
        assert!(text(&page).contains("Tool definitions"));
    }

    #[test]
    fn what_was_said_of_a_changed_permission_leaves_what_a_yes_means_in_sight() {
        let mut page = second_step(two_tools(), &LOOK_ALONE, here());
        let said = Some("Saved to policy.toml.".to_owned());
        page.file_is(with(vec![tracker(&LOOK_ALONE)]), here(), said, LOOK);
        let shown = flat(&page);
        assert!(
            shown.contains("Saved to policy.toml. Approving pins"),
            "{shown}"
        );
    }

    #[test]
    fn a_session_that_began_with_the_server_gets_no_other_version_of_it() {
        let with_it = |servers: &[&str], first: &[&str]| InForce {
            servers: servers.iter().map(|name| (*name).to_owned()).collect(),
            first_servers: first.iter().map(|name| (*name).to_owned()).collect(),
            ..here()
        };
        for (in_force, means) in [
            (
                with_it(&["tracker"], &["tracker"]),
                "This session keeps the version of tracker that it was set up with.",
            ),
            (
                with_it(&[], &["tracker"]),
                "This session began with another version of tracker, so it goes on without it.",
            ),
        ] {
            let means_here = what_a_yes_means(&two_tools(), &[tracker(&LOOK_ALONE)], &in_force);
            assert!(means_here[1].starts_with(means), "{means_here:?}");
        }
    }

    #[test]
    fn a_session_without_the_sandbox_is_told_that_new_ones_get_the_tools() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..here()
        };
        let shown = flat(&second_step(two_tools(), &LOOK_ALONE, outside));
        assert!(shown.contains("so it uses no MCP server"), "{shown}");
        assert!(!shown.contains("next prompt"), "{shown}");
    }
}
