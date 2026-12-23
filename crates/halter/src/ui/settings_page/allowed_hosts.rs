//! The settings page's list of hosts that commands may reach, and the text field that adds one.

use halter_core::host_rule::{HostProblem, host_problem};
use halter_core::policy::{Policy, PolicyChange};
use halter_core::sandbox_setting::SandboxSetting;

use super::{InForce, OnReturn, Question, Row, Sheet};

/// The longest host that can be typed: a name of 253 letters, a colon and a port.
const LONGEST_HOST: usize = 259;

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
        .map(|listed| host_row(listed, in_force))
        .collect()
}

fn host_row(ListedHost { host, scope }: ListedHost, in_force: &InForce) -> Row {
    let project = &in_force.project;
    let (value, about) = match scope {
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
                "You allowed {host} for this session. Allowing it for {project} lets commands in \
                 every new session there send data to it without asking."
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
    if in_force.sandbox == SandboxSetting::Outside {
        about.push(no_sandbox());
    } else if !in_force.reaches(&host) {
        about.push(
            "This session started before policy.toml allowed it, so only new sessions reach it \
             without asking."
                .to_owned(),
        );
    }
    let session_only = matches!(scope, Scope::ThisSession | Scope::SinceTheStart);
    Row {
        name: host.clone(),
        value: value.to_owned(),
        about,
        does: "allow it for this project".to_owned(),
        then: if session_only {
            OnReturn::Open(Sheet::Question(Question::AllowHost(host.clone())))
        } else {
            OnReturn::Nothing
        },
        removes: (scope == Scope::ThisProject).then_some(PolicyChange::Host {
            host,
            allowed: false,
        }),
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
    if letter.is_ascii_graphic() && host.len() < LONGEST_HOST {
        host.push(letter.to_ascii_lowercase());
    }
}

/// Why `host` can't be added to this project's list, in a sentence, or none when it can.
pub(super) fn why_not(host: &str, policy: &Policy) -> Option<String> {
    let in_file = policy.reachable_hosts();
    if in_file.iter().any(|known| known == host) {
        return Some(format!("policy.toml allows {host} already."));
    }
    let problem = host_problem(host, &policy.refused_hosts())?;
    Some(match problem {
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
            "{host} is not a public IP address. Only allowed_hosts in policy.toml can allow it."
        ),
        HostProblem::Refused => {
            format!("A rule refuses {host}: refused_hosts names it, and it wins over this list.")
        }
    })
}

/// What the page says once `host` is on this project's list or off it, where `policy` is the
/// one now in the file.
pub(super) fn saved_host(host: &str, allowed: bool, policy: &Policy, in_force: &InForce) -> String {
    let project = &in_force.project;
    let in_file = policy.reachable_hosts().iter().any(|known| known == host);
    let outside = in_force.sandbox == SandboxSetting::Outside;
    match (allowed, in_file) {
        (true, _) if outside => format!("Saved to policy.toml. {}", no_sandbox()),
        (true, _) => format!(
            "Saved to policy.toml. Commands in {project} can reach {host} now, in this session \
             and in new ones."
        ),
        (false, true) => format!(
            "Removed from this project's list. Another list in policy.toml still allows {host}."
        ),
        (false, false) if outside => format!("Removed from policy.toml. {}", no_sandbox()),
        (false, false) if in_force.reaches(host) => {
            format!("Removed from policy.toml. This session can still reach {host} until it ends.")
        }
        (false, false) => {
            format!("Removed from policy.toml. Commands in {project} can't reach {host} any more.")
        }
    }
}

#[cfg(test)]
mod tests {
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
        here
    }

    /// The list of hosts, with the row `down` below the first chosen.
    fn on_hosts(in_force: InForce, down: usize) -> SettingsPage {
        let mut page = SettingsPage::new(file(HOSTS), in_force);
        press(&mut page, RETURN);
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
                ("new.example", "This session", false),
                ("old.example", "This session", false),
            ]
        );
        let main = text(&SettingsPage::new(file(HOSTS), here()));
        assert!(main.contains("Allowed hosts   6"), "{main}");
        let none = text(&SettingsPage::new(file(""), in_force()));
        assert!(none.contains("Allowed hosts   None"), "{none}");
    }

    #[test]
    fn a_host_of_this_project_leaves_with_x_and_no_other_does() {
        for down in 0..7 {
            let asked = press(&mut on_hosts(here(), down), KeyCode::Char('x'));
            if down == 2 {
                let Asked::Change(_, PolicyChange::Host { host, allowed }) = asked else {
                    panic!("{asked:?}");
                };
                assert_eq!((host.as_str(), allowed), ("api.example", false));
            } else {
                assert_eq!(asked, Asked::Nothing, "row {down}");
            }
        }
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
        for letter in "Cdn.Exx ampleé".chars() {
            press(&mut page, KeyCode::Char(letter));
        }
        assert!(text(&page).contains("cdn.exxample "), "{}", text(&page));
        press_all(&mut page, &[KeyCode::Backspace; 6]);
        page.take_paste(" ample:8443\nother.example");
        press(&mut page, RETURN);
        assert!(text(&page).contains("send data to cdn.example:8443 without"));
        press(&mut page, KeyCode::Esc);
        assert!(text(&page).contains("cdn.example:8443 "), "{}", text(&page));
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
        assert_eq!(why_not("new.example", &policy_of(file(HOSTS))), None);
    }

    #[test]
    fn a_name_takes_no_more_letters_than_a_host_can_have() {
        let mut host = "a".repeat(LONGEST_HOST - 1);
        typed(&mut host, 'b');
        typed(&mut host, 'c');
        assert_eq!(host.len(), LONGEST_HOST);
        assert!(host.ends_with('b'));
    }

    #[test]
    fn a_long_name_shows_its_end_while_it_is_typed() {
        let mut page = on_hosts(here(), 6);
        press(&mut page, RETURN);
        page.take_paste(&format!("{}.the-end", "a".repeat(60)));
        let (lines, _, _) = page.lines(LOOK, 40, &crate::ui::theme::DARK);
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
                "can still reach new.example until it ends",
            ),
            (
                "docs.example",
                false,
                here(),
                "Another list in policy.toml still allows docs.example",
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
