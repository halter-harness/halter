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
use halter_core::pinned_files::PinnedEntry;
use halter_core::pins::{ApprovedServer, Pin, PinChange, PinnedPart, Pins};
use halter_core::policy::{
    LocalServer, Policy, ServerPlace, ServerSettings, ServerWorkspace, is_tool_name,
    offered_tool_name,
};
use halter_core::tool_word::ToolWord;
use halter_mcp::{NoOffer, Offer, ServerTool, first_look};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::exit::Outcome;
use crate::halter_home::{pins_path, policy_path};
use crate::mcp_pages::{FilesPage, Standing, ToolRow, ToolsPage, keys, paragraph};
use crate::mcp_servers::{check_sizes, size};
use crate::os_sandbox::check;
use crate::own_runtime::wait_here;
use crate::review_sandbox::ReviewSandbox;
use crate::sandboxed_server::SandboxedServer;
use crate::signals::Signals;
use crate::text_log::shown;

/// Shows a page and returns the line the user answers with, which is empty when there is none.
/// Fails when the user stops the review.
pub(crate) type Ask<'a> = dyn FnMut(&str) -> Result<String, Outcome> + 'a;

/// How a review ended: the last page to print, and the outcome.
pub(crate) type Ending = (String, Outcome);

/// Reviews the server that the policy file names `name`, on pages of `width` columns.
///
/// Nothing is started before the first yes and nothing is written before the second. The server
/// starts with no network and no workspace, and gets its credentials only after a yes to that.
pub(crate) fn review(name: &str, width: usize, ask: &mut Ask<'_>) -> Result<Ending, Outcome> {
    let server = Reviewed::read(name)?;
    let keys = keys(
        &[
            ("y", "start it and list its tools"),
            ("n", "leave it, as Enter alone does"),
        ],
        width,
    );
    if !is_yes(&ask(&(server.files_page().text(width) + &keys))?) {
        return Ok(nothing_approved(name));
    }
    let mut has_credentials = false;
    let mut offer = match server.start(has_credentials)? {
        Ok(offer) => offer,
        Err(why) if server.local.credentials.is_empty() => return Err(no_list(name, &why)),
        Err(why) => {
            if !is_yes(&ask(&server.credentials_page(&why, width))?) {
                return Ok(nothing_approved(name));
            }
            has_credentials = true;
            server
                .start(has_credentials)?
                .map_err(|why| no_list(name, &why))?
        }
    };
    let mut page = server.tools_page(&offer);
    let mut above = page.text(width);
    loop {
        let problem = problem_with_sizes(name, &page.tools);
        if let Some(problem) = &problem {
            above.push_str(&paragraph(problem, width));
        }
        let can_approve = !page.tools.is_empty() && problem.is_none();
        let can_get_credentials = !has_credentials && !server.local.credentials.is_empty();
        if page.tools.is_empty() && !can_get_credentials {
            return Ok((above, nothing_approved(name).1));
        }
        let keys = tools_keys(&page.tools, can_approve, can_get_credentials, width);
        let answer = ask(&(above + &keys))?;
        above = match answer.as_str() {
            "y" | "yes" if can_approve => return server.approve(&offer, width),
            "n" | "no" | "" => return Ok(nothing_approved(name)),
            "d" if !page.tools.is_empty() => page.full_text(width),
            "c" if can_get_credentials => match server.start(true)? {
                Ok(with_credentials) => {
                    has_credentials = true;
                    offer = with_credentials;
                    page = server.tools_page(&offer);
                    page.text(width)
                }
                Err(why) => paragraph(&format!("{name} did not list its tools. {why}"), width),
            },
            _ => paragraph("Type one of these letters, then Enter.", width),
        };
    }
}

/// A server of the policy file with its files as they were read once, and the yes it has.
struct Reviewed {
    name: String,
    settings: ServerSettings,
    local: LocalServer,
    /// The folders of the projects that use it.
    projects: Vec<PathBuf>,
    install: ExtensionInstall,
    approved: Option<ApprovedServer>,
}

impl Reviewed {
    /// Reads all that the first page shows. Fails when the server can't be approved whatever its
    /// tools are.
    fn read(name: &str) -> Result<Reviewed, Outcome> {
        let place = ReviewSandbox::new()?;
        let settings = settings(&place.policy, name)?;
        let ServerPlace::Local(local) = &settings.place else {
            return Err(cannot_approve(
                name,
                "it is on another machine, and this version of Halter does not use those yet",
            ));
        };
        let install = place
            .install(local)
            .map_err(|error| cannot_approve(name, &error.to_string()))?;
        let folders = &place.policy.extensions.server_folders;
        let projects = folders.get(name).cloned().unwrap_or_default();
        if let Some((path, project)) = inside_a_project(&install, &projects) {
            return Err(cannot_approve(
                name,
                &format!(
                    "{} lies in the project {}, where the commands of a session could change it. \
                     Install the server outside your projects and change its command",
                    path.display(),
                    project.display()
                ),
            ));
        }
        let mut pins = read_pins()?;
        Ok(Reviewed {
            name: name.to_owned(),
            settings: settings.clone(),
            local: local.clone(),
            projects,
            install,
            approved: pins.servers.remove(name),
        })
    }

    fn files_page(&self) -> FilesPage {
        let entries = self.install.pinned().entries();
        let files: Vec<(&String, &String)> = entries
            .iter()
            .filter_map(|(path, entry)| match entry {
                PinnedEntry::File(sha256) => Some((path, sha256)),
                PinnedEntry::Link(_) => None,
            })
            .collect();
        let sizes = files.iter().filter_map(|(path, _)| fs::metadata(path).ok());
        let mut places: Vec<String> = Vec::new();
        for root in self.install.roots() {
            let root = root.display().to_string();
            if !places.contains(&root) {
                places.push(root);
            }
        }
        FilesPage {
            name: self.name.clone(),
            standing: self.standing(),
            command: self.local.command.clone(),
            places,
            files: files.len(),
            bytes: sizes.map(|metadata| metadata.len()).sum(),
            sha256: match files.as_slice() {
                [(_, sha256)] => Some((*sha256).clone()),
                _ => None,
            },
            hosts: self.local.hosts.clone(),
            credentials: self.local.credentials.clone(),
            workspace: self.local.workspace,
            system_checks_certificates: cfg!(target_os = "macos")
                && !self.local.hosts.is_empty()
                && self.install.certificate_check() == CertificateCheck::System,
        }
    }

    fn standing(&self) -> Standing {
        let Some(approved) = &self.approved else {
            return Standing::New;
        };
        let now = Pin {
            settings: self.settings.pinned(),
            files: self.install.pinned().clone(),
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

    /// Starts the server in a sandbox of its own to list its tools, and ends it. The inner failure
    /// is one of a server that ran, which its credentials may cure.
    fn start(&self, with_credentials: bool) -> Result<Result<Offer, String>, Outcome> {
        let place = ReviewSandbox::new()?;
        check(&place.sandbox)?;
        let mut settings = LocalServer {
            hosts: Vec::new(),
            workspace: ServerWorkspace::None,
            ..self.local.clone()
        };
        if !with_credentials {
            settings.credentials.clear();
        }
        let server = SandboxedServer {
            name: self.name.clone(),
            settings,
            approved: Pin {
                files: self.install.pinned().clone(),
                ..Pin::default()
            },
            policy: Arc::clone(&place.policy),
            sandbox: place.sandbox.clone(),
        };
        let looked = wait_here(async {
            let mut signals = Signals::listen()?;
            tokio::select! {
                looked = first_look(&server, &SystemClock) => Ok(looked),
                _ = signals.next() => Err(STOPPED.to_owned()),
            }
        });
        match looked.flatten().map_err(Outcome::CannotRun)? {
            Ok(offer) => Ok(Ok(offer)),
            // The server's last words may hold lines that look like Halter's own.
            Err(NoOffer::Failed(why)) => Ok(Err(why.replace('\n', "; "))),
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
        let names = self.local.credentials.join(", ");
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
        page.push_str(&keys(
            &[
                ("y", "start it with its credentials"),
                ("n", "leave it, as Enter alone does"),
            ],
            width,
        ));
        page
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
        let tools: Vec<ToolRow> = words
            .iter()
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

    /// Writes down the yes to what the pages showed.
    fn approve(&self, offer: &Offer, width: usize) -> Result<Ending, Outcome> {
        let offered = offer.tools.iter();
        let tools: BTreeMap<_, _> = offered
            .filter(|tool| self.settings.tools.contains_key(&tool.name))
            .map(|tool| (tool.name.clone(), tool.pinned()))
            .collect();
        let count = tools.len();
        // Read again, since the user may have approved something else while this waited.
        let mut pins = read_pins()?;
        let approved = ApprovedServer {
            approved_at: SystemClock.now(),
            opening: offer.opening,
            pin: Pin {
                settings: self.settings.pinned(),
                files: self.install.pinned().clone(),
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

/// The last line when the user stopped the review.
pub(crate) const STOPPED: &str = "stopped, and nothing was approved";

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
            "start it again with its credentials, for a server that lists other tools then",
        ));
    }
    rows.push(("n", "approve nothing, as Enter alone does"));
    keys(&rows, width)
}

/// Why no session could start with these tools, if none could.
fn problem_with_sizes(server: &str, tools: &[ToolRow]) -> Option<String> {
    let sizes: Vec<(String, usize)> = tools
        .iter()
        .filter(|tool| tool.word != ToolWord::Off)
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

/// A path of the install that lies in one of `projects`, with that project.
fn inside_a_project<'a>(
    install: &'a ExtensionInstall,
    projects: &'a [PathBuf],
) -> Option<(&'a Path, &'a Path)> {
    projects.iter().find_map(|project| {
        // One that is not there holds nothing.
        let real = fs::canonicalize(project).ok()?;
        let mut paths = install.pinned().paths();
        let path = paths.find(|path| path.starts_with(&real))?;
        Some((path, project.as_path()))
    })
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
