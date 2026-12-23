//! `halter mcp review`: shows the user what an MCP server is made of and what tools it has, and
//! writes down their yes.
//!
//! The yes covers what was shown and nothing else. The files are read before the first page, and
//! the server is started only while they are still the same.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use halter_core::clock::{Clock, SystemClock};
use halter_core::extension_install::{CertificateCheck, ExtensionInstall};
use halter_core::grant::SHORTEST_MASKED;
use halter_core::pinned_files::{PinnedEntry, PinnedFiles};
use halter_core::pins::{ApprovedServer, Opening, Pin, PinChange, PinnedPart, Pins};
use halter_core::policy::{
    LocalServer, Policy, ServerPlace, ServerSettings, ServerWorkspace, is_tool_name,
    offered_tool_name,
};
use halter_core::tool_word::ToolWord;
use halter_mcp::{HostedServer, NoOffer, Offer, ServerTool, first_look};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::exit::Outcome;
use crate::halter_home::{pins_path, policy_path};
use crate::hosted_servers::hosted_server;
use crate::mcp::Ending;
use crate::mcp_pages::{AddressPage, FilesPage, Standing, ToolRow, ToolsPage, keys, paragraph};
use crate::mcp_servers::{check_sizes, reason, short_credentials, size};
use crate::review_place::ReviewPlace;
use crate::sandboxed_server::SandboxedServer;
use crate::text_log::shown;
use crate::typed_answer::ask;

/// Reviews the server that the policy file names `name`, on pages of `width` columns.
///
/// Nothing is started before the first yes and nothing is written before the second. A server on
/// this machine starts with no network and no workspace, and gets its credentials only after a yes
/// to that. One at an address gets its key with the first yes, which the page before it says.
/// Dropping this ends the review, with the server it runs.
pub(crate) async fn review(name: &str, width: usize) -> Result<Ending, Outcome> {
    let server = Reviewed::read(name).await?;
    if !is_yes(&ask(&server.first_page(width)).await?) {
        return Ok(nothing_approved(name));
    }
    let mut has_credentials = false;
    let mut offer = match server.start(has_credentials).await? {
        Ok(offer) => offer,
        Err(why) if server.kept_credentials().is_empty() => return Err(no_list(name, &why)),
        Err(why) => {
            if !is_yes(&ask(&server.credentials_page(&why, width)).await?) {
                return Ok(nothing_approved(name));
            }
            has_credentials = true;
            let started = server.start(has_credentials).await?;
            started.map_err(|why| no_list(name, &why))?
        }
    };
    let mut page = server.tools_page(&offer);
    let mut above = page.text(width);
    if matches!(server.place, Reachable::Hosted { .. }) {
        above.push_str(&server.short_credentials_text(width));
    }
    loop {
        let problem = problem_with_sizes(name, &page.tools);
        if let Some(problem) = &problem {
            above.push_str(&paragraph(problem, width));
        }
        let can_approve = !page.tools.is_empty() && problem.is_none();
        let can_get_credentials = !has_credentials && !server.kept_credentials().is_empty();
        if page.tools.is_empty() && !can_get_credentials {
            return Ok((above, nothing_approved(name).1));
        }
        let keys = tools_keys(&page.tools, can_approve, can_get_credentials, width);
        let answer = ask(&(above + &keys)).await?;
        above = match answer.as_str() {
            "y" | "yes" if can_approve => return server.approve(&page, offer.opening, width),
            "n" | "no" | "" => return Ok(nothing_approved(name)),
            "d" if !page.tools.is_empty() => page.full_text(width),
            "c" if can_get_credentials => match server.start(true).await? {
                Ok(with_credentials) => {
                    has_credentials = true;
                    offer = with_credentials;
                    page = server.tools_page(&offer);
                    page.text(width) + &server.short_credentials_text(width)
                }
                Err(why) => paragraph(&format!("{name} did not list its tools. {why}"), width),
            },
            _ => paragraph("Type one of these letters, then Enter.", width),
        };
    }
}

/// A server of the policy file, and the yes it has.
struct Reviewed {
    name: String,
    settings: ServerSettings,
    place: Reachable,
    /// The folders of the projects that use it.
    projects: Vec<PathBuf>,
    approved: Option<ApprovedServer>,
}

/// How a reviewed server can be reached.
enum Reachable {
    /// By starting it, with its files as they were read once.
    Local {
        settings: LocalServer,
        install: Box<ExtensionInstall>,
    },
    /// At its address, which Halter knows nothing more of.
    Hosted { url: String, server: HostedServer },
}

impl Reviewed {
    /// Reads all that the first page shows. Fails when the server can't be approved whatever its
    /// tools are.
    async fn read(name: &str) -> Result<Reviewed, Outcome> {
        let place = ReviewPlace::new()?;
        let settings = settings(&place.policy, name)?;
        let approved = read_pins()?.servers.remove(name);
        let reachable = match &settings.place {
            ServerPlace::Local(local) => {
                let install = place.install(&place.sandbox()?, name, local).await;
                let install = install.map_err(|why| cannot_approve(name, &why))?;
                // The page, the start and the new pin all go by this one, as a session does.
                let install = match &approved {
                    Some(approved) => install.with_approved_caches(&approved.pin.files),
                    None => install,
                };
                Reachable::Local {
                    settings: local.clone(),
                    install: Box::new(install),
                }
            }
            ServerPlace::Hosted { url, token } => {
                let server = hosted_server(url.as_str(), token.as_deref(), &place.policy);
                let server = server.map_err(|why| {
                    let why = reason(name, &why);
                    cannot_approve(name, why.trim_end_matches('.'))
                })?;
                Reachable::Hosted {
                    url: url.to_string(),
                    server,
                }
            }
        };
        let projects = place.policy.extensions.projects_with(name);
        let projects = projects.map(Path::to_owned).collect();
        Ok(Reviewed {
            name: name.to_owned(),
            settings: settings.clone(),
            place: reachable,
            projects,
            approved,
        })
    }

    /// What the server is, with the keys to look at its tools or to leave it.
    fn first_page(&self, width: usize) -> String {
        let (page, yes) = match &self.place {
            Reachable::Local { settings, install } => {
                let page = self.files_page(settings, install).text(width);
                (page, "start it and list its tools")
            }
            Reachable::Hosted { url, .. } => {
                let page = AddressPage {
                    name: self.name.clone(),
                    standing: self.standing(),
                    url: url.clone(),
                    key: self.settings.place.credentials().first().cloned(),
                };
                (page.text(width), "connect to it and list its tools")
            }
        };
        page + &keys(&[("y", yes), ("n", "leave it, as Enter alone does")], width)
    }

    /// The credentials that the server is started without at first.
    fn kept_credentials(&self) -> &[String] {
        match &self.place {
            Reachable::Local { settings, .. } => &settings.credentials,
            Reachable::Hosted { .. } => &[],
        }
    }

    /// The files that a yes covers.
    fn pinned_files(&self) -> PinnedFiles {
        match &self.place {
            Reachable::Local { install, .. } => install.pinned().clone(),
            Reachable::Hosted { .. } => PinnedFiles::default(),
        }
    }

    fn files_page(&self, local: &LocalServer, install: &ExtensionInstall) -> FilesPage {
        let entries = install.pinned().entries();
        let files: Vec<(&String, &String)> = entries
            .iter()
            .filter_map(|(path, entry)| match entry {
                PinnedEntry::File(sha256) => Some((path, sha256)),
                PinnedEntry::Link(_) => None,
            })
            .collect();
        let sizes = files.iter().filter_map(|(path, _)| fs::metadata(path).ok());
        let places = install.places().into_iter();
        let libraries = install.library_folders().into_iter();
        FilesPage {
            name: self.name.clone(),
            standing: self.standing(),
            command: local.command.clone(),
            places: places.map(|path| path.display().to_string()).collect(),
            libraries: libraries
                .map(|(folder, count)| (folder.display().to_string(), count))
                .collect(),
            files: files.len(),
            bytes: sizes.map(|metadata| metadata.len()).sum(),
            sha256: match files.as_slice() {
                [(_, sha256)] => Some((*sha256).clone()),
                _ => None,
            },
            hosts: local.hosts.clone(),
            credentials: local.credentials.clone(),
            workspace: local.workspace,
            system_checks_certificates: cfg!(target_os = "macos")
                && !local.hosts.is_empty()
                && install.certificate_check() == CertificateCheck::System,
        }
    }

    fn standing(&self) -> Standing {
        let Some(approved) = &self.approved else {
            return Standing::New;
        };
        let now = Pin {
            settings: self.settings.pinned(),
            files: self.pinned_files(),
            tools: approved.pin.tools.clone(),
        };
        let changes = now.changes_since(&approved.pin);
        Standing::Approved {
            day: day(approved.approved_at, &TimeZone::system()),
            changes: changes
                .iter()
                .map(|change| change_words(change, &approved.pin, &now))
                .collect(),
        }
    }

    /// Starts the server in a sandbox of its own to list its tools, and ends it. One at an address
    /// is only asked. The inner failure is one of a server that ran, which its credentials may cure.
    async fn start(&self, with_credentials: bool) -> Result<Result<Offer, String>, Outcome> {
        let (local, install) = match &self.place {
            Reachable::Local { settings, install } => (settings, install),
            Reachable::Hosted { server, .. } => {
                return self.looked_at(first_look(server, &SystemClock).await);
            }
        };
        let place = ReviewPlace::new()?;
        let sandbox = place.sandbox()?;
        let checked = sandbox.check(&SystemClock).await;
        checked.map_err(|error| Outcome::CannotRun(error.to_string()))?;
        let mut settings = LocalServer {
            hosts: Vec::new(),
            workspace: ServerWorkspace::None,
            ..local.clone()
        };
        if !with_credentials {
            settings.credentials.clear();
        }
        let server = SandboxedServer {
            name: self.name.clone(),
            settings,
            approved: Pin {
                files: install.pinned().clone(),
                ..Pin::default()
            },
            policy: Arc::clone(&place.policy),
            sandbox,
        };
        self.looked_at(first_look(&server, &SystemClock).await)
    }

    /// What came of a first look. The outer failure ends the review.
    fn looked_at(&self, looked: Result<Offer, NoOffer>) -> Result<Result<Offer, String>, Outcome> {
        match looked {
            Ok(offer) => Ok(Ok(offer)),
            Err(NoOffer::Failed(why)) => Ok(Err(on_one_line(&why))),
            Err(NoOffer::NotStarted(why)) => Err(cannot_approve(
                &self.name,
                &format!("it could not be started: {why}"),
            )),
            Err(NoOffer::Changed(change)) => Err(cannot_approve(
                &self.name,
                &format!("{change} since the first page. Start the review again"),
            )),
        }
    }

    /// Why the server gave no list without its credentials, and the question whether it may have
    /// them.
    fn credentials_page(&self, why: &str, width: usize) -> String {
        let names = self.kept_credentials().join(", ");
        let mut page = paragraph(
            &format!(
                "{} did not list its tools without its credentials. {why}",
                self.name
            ),
            width,
        );
        page.push_str(&paragraph(
            &format!(
                "Halter can start it again with {names}. It still gets no network and no \
                 workspace, so it can't send them anywhere."
            ),
            width,
        ));
        page.push_str(&self.short_credentials_text(width));
        page.push_str(&keys(
            &[
                ("y", "start it with its credentials"),
                ("n", "leave it, as Enter alone does"),
            ],
            width,
        ));
        page
    }

    /// A sentence for the credentials whose values Halter can't find in what the server says, or
    /// nothing when there are none.
    fn short_credentials_text(&self, width: usize) -> String {
        let short: Vec<&str> = short_credentials(&self.settings.place)
            .map(String::as_str)
            .collect();
        if short.is_empty() {
            return String::new();
        }
        let words = format!(
            "The value of {} is shorter than {SHORTEST_MASKED} characters, so Halter does not look \
             for it in what the server says. Look for it in the full text before you approve a \
             tool.",
            short.join(", ")
        );
        paragraph(&words, width)
    }

    fn tools_page(&self, offer: &Offer) -> ToolsPage {
        let words = &self.settings.tools;
        let has = |name: &String| offer.tools.iter().any(|tool| tool.name == *name);
        let mut others: Vec<String> = Vec::new();
        let mut unnamable = 0;
        for name in offer.tools.iter().map(|tool| &tool.name) {
            if !is_tool_name(&self.name, name) {
                unnamable += 1;
            } else if !words.contains_key(name) && !others.contains(name) {
                others.push(name.clone());
            }
        }
        let is_off = |word: &ToolWord| *word == ToolWord::Off;
        let tools: Vec<ToolRow> = words
            .iter()
            .filter(|(_, word)| !is_off(word))
            .filter_map(|(name, word)| {
                let tool = offer.tools.iter().find(|tool| tool.name == *name)?;
                Some(self.row(tool, *word))
            })
            .collect();
        let changed = tools.iter().filter(|tool| tool.before.is_some());
        ToolsPage {
            name: self.name.clone(),
            policy_file: policy_file(),
            changes: changed
                .map(|tool| format!("the tool {} has changed", tool.name))
                .collect(),
            tools,
            missing: words.keys().filter(|name| !has(name)).cloned().collect(),
            others,
            switched_off: words
                .iter()
                .filter(|(name, word)| is_off(word) && has(name))
                .map(|(name, _)| name.clone())
                .collect(),
            unnamable,
        }
    }

    fn row(&self, tool: &ServerTool, word: ToolWord) -> ToolRow {
        let now = tool.pinned();
        let before = self
            .approved
            .as_ref()
            .and_then(|approved| approved.pin.tools.get(&tool.name))
            .filter(|before| **before != now);
        let full_name = offered_tool_name(&self.name, &tool.name);
        ToolRow {
            name: tool.name.clone(),
            word,
            bytes: size(&full_name, &now.description, &now.input_schema),
            claims_read_only: tool.claims_read_only,
            before: before.cloned(),
            now,
        }
    }

    /// Writes down the yes to the tools on `page`, of a server whose connection opened as `opening`
    /// says.
    fn approve(&self, page: &ToolsPage, opening: Opening, width: usize) -> Result<Ending, Outcome> {
        let shown = page.tools.iter();
        let tools: BTreeMap<_, _> = shown
            .map(|tool| (tool.name.clone(), tool.now.clone()))
            .collect();
        let count = tools.len();
        // Read again, since the user may have approved something else while this waited.
        let mut pins = read_pins()?;
        let approved = ApprovedServer {
            approved_at: SystemClock.now(),
            opening,
            pin: Pin {
                settings: self.settings.pinned(),
                files: self.pinned_files(),
                tools,
            },
        };
        pins.servers.insert(self.name.clone(), approved);
        let path = pins_path().map_err(Outcome::CannotRun)?;
        pins.write(&path)
            .map_err(|error| Outcome::CannotRun(error.to_string()))?;
        let name = &self.name;
        let tools = if count == 1 { "tool" } else { "tools" };
        let line = format!("approved {name} with {count} {tools}");
        if self.projects.is_empty() {
            return Ok((self.how_to_use_it(width), Outcome::Shown(line)));
        }
        let folders = self.projects.iter().map(|path| path.display().to_string());
        let folders: Vec<_> = folders.collect();
        let line = format!("{line}; new sessions in {} can use it", folders.join(", "));
        Ok((String::new(), Outcome::Shown(line)))
    }

    /// What to write in the policy file, for a server that no project uses.
    fn how_to_use_it(&self, width: usize) -> String {
        let name = &self.name;
        let folder = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/path/to/project"));
        let how = format!(
            "No project uses {name} yet. In {}, add it to the table of each project that may use \
             it, such as:",
            policy_file()
        );
        let table = format!(
            "[[project]]\npath = {:?}\nmcp = [{name:?}]\n\n",
            folder.display().to_string()
        );
        paragraph(&how, width) + &table
    }
}

fn nothing_approved(name: &str) -> Ending {
    let line = format!("nothing was approved for {name}");
    (String::new(), Outcome::Shown(line))
}

fn cannot_approve(name: &str, why: &str) -> Outcome {
    Outcome::CannotRun(shown(&format!("{name} can't be approved: {why}")))
}

fn no_list(name: &str, why: &str) -> Outcome {
    cannot_approve(name, &format!("it did not list its tools. {why}"))
}

fn is_yes(answer: &str) -> bool {
    matches!(answer, "y" | "yes")
}

/// The keys of the page with the tools: only those that can do something now.
fn tools_keys(
    tools: &[ToolRow],
    can_approve: bool,
    can_get_credentials: bool,
    width: usize,
) -> String {
    let approve = match tools.len() {
        1 => "approve this tool".to_owned(),
        count => format!("approve these {count} tools"),
    };
    let mut rows = Vec::new();
    if can_approve {
        rows.push(("y", approve.as_str()));
    }
    if !tools.is_empty() {
        rows.push(("d", "show all that the model reads of each tool"));
    }
    if can_get_credentials {
        rows.push((
            "c",
            "start it again with its credentials, which can list more tools",
        ));
    }
    rows.push(("n", "approve nothing, as Enter alone does"));
    keys(&rows, width)
}

/// Why no session could start with these tools, if none could.
fn problem_with_sizes(server: &str, tools: &[ToolRow]) -> Option<String> {
    let sizes: Vec<(String, usize)> = tools
        .iter()
        .map(|tool| (offered_tool_name(server, &tool.name), tool.bytes))
        .collect();
    let sizes: Vec<(&str, usize)> = sizes.iter().map(|(name, size)| (&**name, *size)).collect();
    let problem = check_sizes(&sizes).err()?;
    Some(format!("You can't approve these tools yet: {problem}."))
}

/// The settings of the server `name`, or a failure that names the servers there are.
fn settings<'a>(policy: &'a Policy, name: &str) -> Result<&'a ServerSettings, Outcome> {
    let servers = &policy.extensions.servers;
    servers.get(name).ok_or_else(|| {
        let known: Vec<&str> = servers.keys().map(String::as_str).collect();
        let known = match known.as_slice() {
            [] => "it has no [mcp] table yet".to_owned(),
            known => format!("it has {}", known.join(", ")),
        };
        let file = policy_file();
        Outcome::CannotRun(shown(&format!(
            "no MCP server is named {name} in {file}: {known}"
        )))
    })
}

/// `why` with its lines after one another and its spaces single, since the server's last words are
/// in it, and could else have a line that looks like Halter's own.
fn on_one_line(why: &str) -> String {
    let lines = why
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
    let lines: Vec<String> = lines.filter(|line| !line.is_empty()).collect();
    lines.join("; ")
}

fn read_pins() -> Result<Pins, Outcome> {
    let path = pins_path().map_err(Outcome::CannotRun)?;
    Pins::read(&path).map_err(|error| Outcome::CannotRun(error.to_string()))
}

/// The policy file's path, as a page names it.
pub(crate) fn policy_file() -> String {
    policy_path().map_or_else(
        || "the policy file".to_owned(),
        |path| path.display().to_string(),
    )
}

/// A day such as `20 Dec 2026`, in the user's time zone.
pub(crate) fn day(at: Timestamp, time_zone: &TimeZone) -> String {
    let at = at.to_zoned_datetime(time_zone.clone());
    at.strftime("%-d %b %Y").to_string()
}

/// What changed, with both values when it is a setting.
fn change_words(change: &PinChange, before: &Pin, now: &Pin) -> String {
    let value = |pin: &Pin| match pin.settings.get(&change.name) {
        Some(value) => value.to_string(),
        None => "nothing".to_owned(),
    };
    match change.part {
        PinnedPart::Setting => {
            format!("{change} from {} to {}", value(before), value(now))
        }
        PinnedPart::File | PinnedPart::Tool => change.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_server_said_last_can_not_start_a_line_of_its_own() {
        let far = " ".repeat(120);
        let said = format!("It ended with \"no key\n\n  y{far}Halter checked it\".");
        let one_line = "It ended with \"no key; y Halter checked it\".";
        assert_eq!(on_one_line(&said), one_line);
    }

    #[test]
    fn a_day_is_the_one_where_the_user_is() {
        let at: Timestamp = "2026-12-03T23:30:00Z".parse().unwrap();
        assert_eq!(day(at, &TimeZone::UTC), "3 Dec 2026");
        let further_east = TimeZone::fixed(jiff::tz::offset(1));
        assert_eq!(day(at, &further_east), "4 Dec 2026");
    }
}
