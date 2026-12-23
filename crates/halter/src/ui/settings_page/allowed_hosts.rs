//! The settings page's list of hosts that commands may reach, and the text field that adds one.

use halter_core::host_rule::{HostProblem, HostReach, HostRule};
use halter_core::policy::Policy;
use halter_core::sandbox::session_sandbox::commands_host_rule;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::unseen_characters::with_unseen_written_out;

use super::{InForce, OnReturn, Question, Removal, Row, Sheet};

/// A host that commands may reach, and where that holds.
#[derive(Debug, PartialEq, Eq)]
struct ListedHost {
    host: String,
    scope: Scope,
}

/// Where a host is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// In every project, by the policy file.
    AllProjects,
    /// In this project, by an entry that the page can take away.
    ThisProject,
    /// In this project, by a list that the page doesn't change.
    ThisProjectByHand,
    /// In the open session only, by a yes of the user.
    ThisSession,
    /// In the open session only, since the policy file allowed it when the session started.
    SinceTheStart,
}

/// Every host that commands may reach in the open session or in new ones, once, with the widest
/// scope it has.
fn listed(policy: &Policy, in_force: &InForce) -> Vec<ListedHost> {
    let this_project = |host: &String| {
        if policy.own_public_hosts.contains(host) {
            Scope::ThisProject
        } else {
            Scope::ThisProjectByHand
        }
    };
    let in_file = policy.reachable_hosts();
    let everywhere = policy.hosts_everywhere.iter();
    let hosts = everywhere
        .map(|host| (host, Scope::AllProjects))
        .chain(in_file.iter().map(|host| (host, this_project(host))))
        .chain(
            in_force
                .session_hosts
                .iter()
                .map(|host| (host, Scope::ThisSession)),
        )
        .chain(
            in_force
                .policy_hosts
                .iter()
                .map(|host| (host, Scope::SinceTheStart)),
        );
    let mut listed: Vec<ListedHost> = Vec::new();
    for (host, scope) in hosts {
        if listed.iter().all(|known| known.host != *host) {
            listed.push(ListedHost {
                host: host.clone(),
                scope,
            });
        }
    }
    listed
}

/// The row that opens the list.
pub(super) fn settings_row(policy: &Policy, in_force: &InForce) -> Row {
    let (value, more) = match in_force.sandbox {
        SandboxSetting::Os => match listed(policy, in_force).len() {
            0 => ("None".to_owned(), None),
            count => (count.to_string(), None),
        },
        SandboxSetting::Outside => ("Every host".to_owned(), Some(no_sandbox())),
    };
    let about = "The hosts that commands can reach without asking. Any other host needs a yes, \
        which lasts for the session.";
    Row {
        name: "Allowed hosts".to_owned(),
        value,
        about: vec![more.unwrap_or_else(|| about.to_owned())],
        does: "open the allowed hosts".to_owned(),
        then: OnReturn::Open(Sheet::Hosts),
        more: Vec::new(),
        removes: None,
    }
}

fn no_sandbox() -> String {
    "This session runs without Halter's sandbox, so its commands can reach every host. The list \
     counts in sessions with the sandbox."
        .to_owned()
}

/// The rows of the list, without the one that adds a host.
pub(super) fn host_rows(policy: &Policy, in_force: &InForce) -> Vec<Row> {
    listed(policy, in_force)
        .into_iter()
        .map(|listed| host_row(listed, policy, in_force))
        .collect()
}

/// The rule for hosts that a new session goes by.
fn new_sessions_rule(policy: &Policy) -> HostRule {
    commands_host_rule(policy).expect("a policy file with a bad host is never shown")
}

fn host_row(ListedHost { host, scope }: ListedHost, policy: &Policy, in_force: &InForce) -> Row {
    let project = &in_force.project;
    let session_only = matches!(scope, Scope::ThisSession | Scope::SinceTheStart);
    let new_sessions_reach = new_sessions_rule(policy).reach_of(&host);
    // A host of the session alone can go on this project's list only as a typed one could.
    let addable = session_only.then(|| new_host(&host, policy));
    let (value, about) = match scope {
        Scope::AllProjects | Scope::ThisProject | Scope::ThisProjectByHand
            if new_sessions_reach == HostReach::Nothing =>
        {
            let scope = if scope == Scope::AllProjects {
                "All projects"
            } else {
                "This project"
            };
            (scope, refused(&host))
        }
        Scope::AllProjects => (
            "All projects",
            format!(
                "policy.toml allows {host} in every project. To take it away, edit allowed_hosts \
                 under [network]."
            ),
        ),
        Scope::ThisProject => (
            "This project",
            format!("Commands in {project} can send data to {host} without asking."),
        ),
        Scope::ThisProjectByHand => (
            "This project",
            format!(
                "Commands in {project} can send data to {host} without asking. To take it away, \
                 edit the lists of hosts in policy.toml."
            ),
        ),
        Scope::ThisSession => (
            "This session",
            format!(
                "You allowed {host} for this session, so its commands can send data to it \
                 without asking."
            ),
        ),
        Scope::SinceTheStart => (
            "This session",
            format!(
                "policy.toml no longer allows {host}. This session can still reach it until it \
                 ends."
            ),
        ),
    };
    let mut about = vec![about];
    let then = match addable {
        Some(Ok(host)) => {
            about.push(format!(
                "Allowing it for {project} does the same in every new session there."
            ));
            OnReturn::Open(Sheet::Question(Question::AllowHost(host)))
        }
        Some(Err(why)) => {
            about.push(why);
            OnReturn::Nothing
        }
        None => OnReturn::Nothing,
    };
    if in_force.sandbox == SandboxSetting::Outside {
        about.push(no_sandbox());
    } else if in_force.reach_of(&host) == HostReach::Nothing
        && new_sessions_reach != HostReach::Nothing
    {
        about.push(
            "This session started with other settings, so only new sessions reach it without \
             asking."
                .to_owned(),
        );
    }
    Row {
        name: host.clone(),
        value: value.to_owned(),
        about,
        does: "allow it for this project".to_owned(),
        then,
        more: Vec::new(),
        removes: match scope {
            Scope::ThisProject => Some(Removal::ProjectHost(host)),
            Scope::ThisSession => Some(Removal::SessionHost(host)),
            Scope::AllProjects | Scope::ThisProjectByHand | Scope::SinceTheStart => None,
        },
    }
}

/// The row that adds a host.
pub(super) fn add_row(in_force: &InForce) -> Row {
    Row {
        name: "Add a host".to_owned(),
        value: String::new(),
        about: vec![format!(
            "Lets commands in {} reach one more host, in this session and in new ones.",
            in_force.project
        )],
        does: "type a host".to_owned(),
        then: OnReturn::Open(Sheet::AddHost(String::new())),
        more: Vec::new(),
        removes: None,
    }
}

/// What the text field says above what is typed.
pub(super) fn what_to_type() -> &'static str {
    "Type one host name, such as pypi.org. A port after a colon is allowed too, such as \
     pypi.org:8443."
}

/// Puts `letter` at the end of a host that is typed. A host holds no spaces.
pub(super) fn typed(host: &mut String, letter: char) {
    if !letter.is_whitespace() && !letter.is_control() {
        host.push(letter);
    }
}

fn refused(host: &str) -> String {
    format!("A rule refuses {host}: refused_hosts in policy.toml covers it, and that rule wins.")
}

/// The host that `text` names, in the form the file gets, or why it can't be added to this
/// project's list, in a sentence.
pub(super) fn new_host(text: &str, policy: &Policy) -> Result<String, String> {
    let rule = new_sessions_rule(policy);
    let shown = with_unseen_written_out(text);
    let host = rule.read_new_host(text).map_err(|problem| match problem {
        HostProblem::NotAHost => {
            "That is not a host. Leave out https:// and everything after the name or the port."
                .to_owned()
        }
        HostProblem::EveryNameUnder => {
            "This page allows one host at a time. To allow every name under a domain, edit \
             policy.toml."
                .to_owned()
        }
        HostProblem::PrivateAddress => format!(
            "{shown} is not a public IP address. Only allowed_hosts in policy.toml can allow it."
        ),
        HostProblem::Refused => refused(&shown),
    })?;
    match rule.reach_of(&host) {
        HostReach::Whole => Err(format!("policy.toml allows {host} already.")),
        HostReach::SomePorts | HostReach::Nothing => Ok(host),
    }
}

/// What the page says once `host` is on this project's list or off it, where `policy` is the
/// one now in the file.
pub(super) fn saved_host(host: &str, allowed: bool, policy: &Policy, in_force: &InForce) -> String {
    let project = &in_force.project;
    let done = if allowed {
        "Saved to policy.toml."
    } else {
        "Removed from policy.toml."
    };
    if in_force.sandbox == SandboxSetting::Outside {
        return format!("{done} {}", no_sandbox());
    }
    let here = in_force.reach_of(host) != HostReach::Nothing;
    let in_new_sessions = new_sessions_rule(policy).reach_of(host) != HostReach::Nothing;
    let now = match (allowed, here) {
        (true, true) => {
            format!("Commands in {project} can reach {host} now, in this session and in new ones.")
        }
        (true, false) => format!(
            "A rule that this session started with refuses {host}, so only new sessions reach it."
        ),
        (false, _) if in_new_sessions => {
            format!("Another entry in policy.toml still allows {host}.")
        }
        (false, true) if in_force.session_hosts.iter().any(|allowed| allowed == host) => {
            format!("You also allowed {host} for this session, so it can still reach it.")
        }
        (false, true) => format!("This session can still reach {host} until it ends."),
        (false, false) => format!("Commands in {project} can't reach {host} any more."),
    };
    format!("{done} {now}")
}

/// What the page says once `host`, which the user had allowed for the session, is taken back.
pub(crate) fn taken_back(host: &str, in_force: &InForce) -> String {
    match in_force.reach_of(host) {
        HostReach::Nothing => {
            format!("This session can't reach {host} without asking any more.")
        }
        HostReach::Whole | HostReach::SomePorts => {
            format!("Another entry still lets this session reach {host}.")
        }
    }
}

#[cfg(test)]
mod tests {
    use halter_core::policy::PolicyChange;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{LOOK, file, in_force, press, press_all, text};
    use super::super::{Asked, PolicyFile, SettingsPage};
    use super::*;

    const DOWN: KeyCode = KeyCode::Down;
    const RETURN: KeyCode = KeyCode::Enter;

    /// The policy of a user who allows a host in every project, and in this one two by hand and
    /// two that the page may take away.
    const HOSTS: &str = r#"
[network]
allowed_hosts = ["pypi.org"]

[rules]
refused_hosts = ["uploads.example", "*.ads.example"]

[[project]]
path = "/project"
allowed_hosts = ["staging.example"]
public_hosts = ["api.example", "pypi.org"]

[[project]]
path = "/"
public_hosts = ["docs.example"]
"#;

    /// The rule of a session whose policy allows `hosts` and whose user allowed `since`.
    fn allowing(hosts: &[String], since: &[String]) -> HostRule {
        let mut rule = HostRule::new(hosts, &["dark.example".to_owned()]).unwrap();
        for host in since {
            rule.allow(host).unwrap();
        }
        rule
    }

    fn policy_of(file: PolicyFile) -> Policy {
        file.policy.unwrap()
    }

    /// A session that started with those hosts, one more that is gone from the file since, and one
    /// the user allowed.
    fn here() -> InForce {
        let mut here = in_force();
        here.policy_hosts = policy_of(file(HOSTS)).reachable_hosts();
        here.policy_hosts.push("old.example".to_owned());
        here.session_hosts = vec!["new.example".to_owned(), "api.example".to_owned()];
        here.host_rule = Some(allowing(&here.policy_hosts, &here.session_hosts));
        here
    }

    /// The list of hosts, with the row `down` below the first chosen.
    fn on_hosts(in_force: InForce, down: usize) -> SettingsPage {
        let mut page = SettingsPage::new(file(HOSTS), in_force);
        press_all(&mut page, &[DOWN, DOWN, DOWN, RETURN]);
        for _ in 0..down {
            press(&mut page, DOWN);
        }
        page
    }

    fn allows(host: &str) -> PolicyChange {
        PolicyChange::Host {
            host: host.to_owned(),
            allowed: true,
        }
    }

    #[test]
    fn each_host_is_listed_once_with_the_widest_scope_it_has() {
        let rows = host_rows(&policy_of(file(HOSTS)), &here());
        let rows: Vec<_> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.value.as_str(), row.removes.is_some()))
            .collect();
        assert_eq!(
            rows,
            [
                ("pypi.org", "All projects", false),
                ("staging.example", "This project", false),
                ("api.example", "This project", true),
                ("docs.example", "This project", false),
                ("new.example", "This session", true),
                ("old.example", "This session", false),
            ]
        );
        let main = text(&SettingsPage::new(file(HOSTS), here()));
        assert!(main.contains("Allowed hosts   6"), "{main}");
        let none = text(&SettingsPage::new(file(""), in_force()));
        assert!(none.contains("Allowed hosts   None"), "{none}");
    }

    #[test]
    fn x_takes_away_a_host_of_this_project_or_this_session_and_no_other() {
        for down in 0..7 {
            let asked = press(&mut on_hosts(here(), down), KeyCode::Char('x'));
            if down == 2 {
                let Asked::Change(_, PolicyChange::Host { host, allowed }) = asked else {
                    panic!("{asked:?}");
                };
                assert_eq!((host.as_str(), allowed), ("api.example", false));
            } else if down == 4 {
                assert_eq!(asked, Asked::TakeBack("new.example".to_owned()));
            } else {
                assert_eq!(asked, Asked::Nothing, "row {down}");
            }
        }
    }

    #[test]
    fn a_host_taken_back_is_said_to_need_a_question_unless_the_policy_allows_it() {
        let mut here = here();
        here.session_hosts.clear();
        here.host_rule = Some(allowing(&here.policy_hosts, &[]));
        assert_eq!(
            taken_back("new.example", &here),
            "This session can't reach new.example without asking any more."
        );
        assert_eq!(
            taken_back("old.example", &here),
            "Another entry still lets this session reach old.example."
        );
    }

    #[test]
    fn return_offers_a_host_of_this_session_alone_to_the_project_after_a_yes() {
        for down in 0..4 {
            let mut page = on_hosts(here(), down);
            press_all(&mut page, &[RETURN]);
            assert_eq!(page.escape(), "go back", "row {down} opens nothing");
            assert!(text(&page).contains("Allowed hosts"));
        }
        for (down, host) in [(4, "new.example"), (5, "old.example")] {
            let mut page = on_hosts(here(), down);
            assert_eq!(press(&mut page, RETURN), Asked::Nothing);
            let question = text(&page);
            assert!(question.contains("Allow this host in every session?"));
            assert!(
                question.contains(&format!("send data to {host}")),
                "{question}"
            );
            let asked = press(&mut page, KeyCode::Char('y'));
            assert!(
                matches!(&asked, Asked::Change(_, change) if *change == allows(host)),
                "{asked:?}"
            );
            assert!(text(&page).contains("Add a host"), "the list is back");
        }
    }

    #[test]
    fn a_typed_host_is_asked_about_and_the_list_comes_back() {
        let mut page = on_hosts(here(), 6);
        press(&mut page, RETURN);
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(
            text(&page).contains("Type one host name"),
            "nothing is typed"
        );
        for letter in "Cdn.Exx ample\t".chars() {
            press(&mut page, KeyCode::Char(letter));
        }
        assert!(text(&page).contains("Cdn.Exxample "), "{}", text(&page));
        press_all(&mut page, &[KeyCode::Backspace; 6]);
        page.take_paste(" ample:8443\nother.example");
        press(&mut page, RETURN);
        assert!(text(&page).contains("send data to cdn.example:8443 without"));
        press(&mut page, KeyCode::Esc);
        assert!(text(&page).contains("Cdn.Example:8443 "), "{}", text(&page));
        press(&mut page, RETURN);
        let asked = press(&mut page, KeyCode::Char('y'));
        assert!(
            matches!(&asked, Asked::Change(_, change) if *change == allows("cdn.example:8443")),
            "{asked:?}"
        );
        assert!(text(&page).contains("Host "), "the list is back");
    }

    #[test]
    fn a_pasted_text_changes_nothing_where_no_host_is_typed() {
        let mut page = on_hosts(here(), 2);
        let before = page.clone();
        page.take_paste("x\ny\n");
        assert_eq!(page, before);
    }

    #[test]
    fn a_host_that_cannot_be_added_is_said_and_asked_about_no_further() {
        for (host, words) in [
            ("https://pypi.org/simple", "That is not a host."),
            ("*.example", "one host at a time"),
            ("10.0.0.7", "10.0.0.7 is not a public IP address."),
            ("uploads.example", "A rule refuses uploads.example"),
            ("a.ads.example", "A rule refuses a.ads.example"),
            ("docs.example", "policy.toml allows docs.example already."),
        ] {
            let mut page = on_hosts(here(), 6);
            press(&mut page, RETURN);
            page.take_paste(host);
            assert_eq!(press(&mut page, RETURN), Asked::Nothing);
            let shown = text(&page);
            assert!(shown.contains(words), "{shown}");
            assert!(shown.contains("Type one host name"), "{shown}");
            press(&mut page, KeyCode::Backspace);
            assert!(!text(&page).contains(words), "it is said until a key");
        }
        let policy = policy_of(file(HOSTS));
        assert_eq!(
            new_host("New.Example", &policy),
            Ok("new.example".to_owned())
        );
        // Only one of its ports is allowed, so the rest can still be added.
        let one_port = policy_of(file("[network]\nallowed_hosts = [\"tls.example:443\"]\n"));
        assert_eq!(
            new_host("tls.example", &one_port),
            Ok("tls.example".to_owned())
        );
        assert!(new_host("tls.example:443", &one_port).is_err());
    }

    #[test]
    fn a_name_in_other_letters_is_asked_about_as_what_it_really_is() {
        let mut page = on_hosts(here(), 6);
        press(&mut page, RETURN);
        // The first letter is a Cyrillic one that looks like a Latin a.
        page.take_paste("\u{430}pi.example");
        press(&mut page, RETURN);
        let question = text(&page);
        assert!(
            question.contains("send data to xn--pi-6kc.example"),
            "{question}"
        );
    }

    #[test]
    fn a_host_of_the_session_that_no_typed_one_could_be_is_offered_to_nothing() {
        let policy = "[network]\nallowed_hosts = [\"*.cdn.example\"]\n\
                      [rules]\nrefused_hosts = [\"dark.example\"]\n";
        let mut here = in_force();
        here.policy_hosts = ["*.example.org", "10.0.0.7", "dark.example"]
            .map(str::to_owned)
            .to_vec();
        here.session_hosts = vec!["a.cdn.example".to_owned()];
        here.host_rule = Some(allowing(&here.policy_hosts, &here.session_hosts));
        for (down, host, words) in [
            (
                1,
                "a.cdn.example",
                "policy.toml allows a.cdn.example already.",
            ),
            (2, "*.example.org", "one host at a time"),
            (3, "10.0.0.7", "not a public IP address"),
            (4, "dark.example", "A rule refuses dark.example"),
        ] {
            let mut page = SettingsPage::new(file(policy), here.clone());
            press_all(&mut page, &[DOWN, DOWN, DOWN, RETURN]);
            press_all(&mut page, &vec![DOWN; down]);
            let shown = text(&page);
            assert!(shown.contains(&format!("❯  {host}")), "{shown}");
            assert!(shown.contains(words), "{shown}");
            assert_eq!(press(&mut page, RETURN), Asked::Nothing);
            assert_eq!(text(&page), shown, "return opens nothing");
        }
    }

    #[test]
    fn a_host_that_the_file_also_refuses_is_said_to_be_refused() {
        let policy = "[network]\nallowed_hosts = [\"api.dark.example\"]\n\
                      [rules]\nrefused_hosts = [\"*.dark.example\"]\n";
        let rows = host_rows(&policy_of(file(policy)), &in_force());
        assert_eq!(rows[0].value, "All projects");
        assert_eq!(rows[0].about, [refused("api.dark.example")]);
    }

    #[test]
    fn return_with_no_host_typed_says_and_asks_nothing() {
        let mut page = on_hosts(here(), 6);
        press(&mut page, RETURN);
        let empty = text(&page);

        assert_eq!(press(&mut page, RETURN), Asked::Nothing);

        assert_eq!(text(&page), empty);
    }

    #[test]
    fn a_page_says_which_line_its_first_row_is_on() {
        for page in [SettingsPage::new(file(HOSTS), here()), on_hosts(here(), 0)] {
            let shown = page.lines(LOOK, 100, &crate::ui::theme::DARK);
            assert_eq!(
                shown.in_sight.start, shown.first_row,
                "the first row is chosen"
            );
        }
    }

    #[test]
    fn a_row_of_the_list_is_cut_at_the_margin() {
        let mut here = here();
        here.session_hosts = vec!["aaaaaaaaaaaa.example".to_owned()];
        let page = on_hosts(here, 0);
        let lines = page.lines(LOOK, 40, &crate::ui::theme::DARK).lines;
        let host = lines.iter().find(|line| line.to_string().contains("aaa"));
        assert_eq!(host.unwrap().width(), 40 - crate::ui::item_lines::MARGIN);
    }

    #[test]
    fn a_long_name_shows_its_end_while_it_is_typed() {
        let mut page = on_hosts(here(), 6);
        press(&mut page, RETURN);
        page.take_paste(&format!("{}.the-end", "a".repeat(60)));
        let lines = page.lines(LOOK, 40, &crate::ui::theme::DARK).lines;
        let field = lines
            .iter()
            .find(|line| line.to_string().contains("the-end"));
        assert_eq!(field.map(ratatui::text::Line::width), Some(40));
    }

    #[test]
    fn what_a_change_of_a_host_came_to_is_said_for_this_session_and_new_ones() {
        let policy = policy_of(file(HOSTS));
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..here()
        };
        for (host, allowed, in_force, words) in [
            (
                "api.example",
                true,
                here(),
                "can reach api.example now, in this session and in new",
            ),
            (
                "api.example",
                true,
                outside.clone(),
                "commands can reach every host",
            ),
            (
                "gone.example",
                false,
                here(),
                "can't reach gone.example any more",
            ),
            (
                "gone.example",
                false,
                outside,
                "commands can reach every host",
            ),
            (
                "new.example",
                false,
                here(),
                "You also allowed new.example for this session",
            ),
            (
                "old.example",
                false,
                here(),
                "can still reach old.example until it ends",
            ),
            (
                "docs.example",
                false,
                here(),
                "Another entry in policy.toml still allows docs.example",
            ),
        ] {
            let said = saved_host(host, allowed, &policy, &in_force);
            assert!(said.contains(words), "{said}");
        }
    }

    #[test]
    fn a_host_added_to_the_file_by_hand_says_that_this_session_does_not_reach_it_yet() {
        let about = |in_force: &InForce| {
            host_rows(&policy_of(file(HOSTS)), in_force)[3]
                .about
                .join(" ")
        };
        assert!(!about(&here()).contains("only new sessions"));
        assert!(about(&in_force()).contains("only new sessions reach it"));
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        assert!(about(&outside).contains("commands can reach every host"));
        assert!(!about(&outside).contains("only new sessions"));
        let main = text(&SettingsPage::new(file(HOSTS), outside));
        assert!(main.contains("Allowed hosts   Every host"), "{main}");
    }
}
