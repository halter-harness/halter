//! The two steps in which the settings page shows an MCP server before the user approves it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use halter_core::clock::Clock;
use halter_core::pins::{Opening, Pin, PinnedTool};
use halter_core::policy::{ServerWorkspace, is_tool_name};
use halter_core::tool_word::ToolWord;
use halter_mcp::Offer;

use crate::credentials::Credentials;
use crate::exit::Outcome;
use crate::mcp_pages::{FilesPage, ToolRow, tools_in_full};
use crate::mcp_review::{Reachable, Reviewed, keep_yes, no_list};
use crate::mcp_servers::{reason, with_credentials};
use crate::own_runtime::wait_here;
use crate::page_lines::{listed, quoted, safe, size_words};
use crate::standing::Standing;

/// An MCP server as a review has read it, before it was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadServer {
    /// Its name in the policy file.
    pub(crate) name: String,
    /// What it is and what a session gives it, each with its label.
    pub(crate) facts: Vec<(&'static str, String)>,
    /// What else there is to know before it is started, in paragraphs.
    pub(crate) notes: Vec<String>,
    /// What `y` does, in words that follow the key.
    pub(crate) next: String,
    /// All that there is to show of it, as text.
    pub(crate) in_full: String,
    /// The project of the session that it is reviewed in.
    workspace: PathBuf,
    /// The tools that Halter wrote to the policy file in this review, each of them off.
    pub(crate) listed: BTreeSet<String>,
    /// Its settings and its files.
    pin: Pin,
}

/// A server that was started for a review, and what it offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OfferingServer {
    pub(crate) read: ReadServer,
    /// The tools that it has and the policy file names, in the order of the file.
    pub(crate) tools: Vec<OfferedTool>,
    /// What there is to say of its other tools, in paragraphs.
    pub(crate) notes: Vec<String>,
    /// All that the model would read of each tool, as text.
    pub(crate) in_full: String,
    /// Whether it ran without the credentials that a session gives it.
    pub(crate) lacks_credentials: bool,
    /// The tools that the policy file named when it was read, whether or not the server has them.
    pub(crate) named: BTreeSet<String>,
    /// Whether the file named no tool but those that Halter wrote there in this review. `named` and
    /// `tools` hold each tool that the server has and a model can be offered then, and the file has
    /// to get them before the user can choose.
    pub(crate) names_no_other: bool,
    opening: Opening,
}

/// A tool as the server describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OfferedTool {
    pub(crate) name: String,
    /// The bytes it takes in each request.
    pub(crate) bytes: usize,
    /// Whether the user approved it as something else.
    pub(crate) has_changed: bool,
    pub(crate) now: PinnedTool,
}

/// What came of starting a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Started {
    /// It listed its tools.
    Offers(Box<OfferingServer>),
    /// It did not, for this reason, and it had to do without its credentials.
    WantsCredentials(Box<ReadServer>, String),
}

impl ReadServer {
    /// Reads the server `name` of the policy file for the project in `workspace` and starts nothing,
    /// with all that there is to show of it in rows of at most `width` columns. Fails with a
    /// sentence on why it can't be approved, also when a session could not give it a credential.
    pub(crate) fn read(
        name: &str,
        workspace: &Path,
        credentials: &Credentials,
        width: usize,
    ) -> Result<ReadServer, String> {
        let server = wait_here(Reviewed::read(name, Some(workspace), credentials))?
            .map_err(|outcome| sentence(&outcome))?;
        if let Reachable::Local { settings, .. } = &server.place {
            with_credentials(settings, credentials)
                .map_err(|why| format!("Halter can't review {name} yet: {}", reason(name, &why)))?;
        }
        Ok(of(&server, workspace, width))
    }

    /// Starts it in a sandbox with no network and no workspace, asks it for its tools and ends it.
    /// It gets its `credentials` only `with_credentials`. One that Halter does not run is asked at
    /// its address, with its key. Dropping this ends what runs. Fails with a sentence on why the
    /// server can't be approved, also when it is no longer as it was read.
    pub(crate) async fn start(
        self,
        credentials: &Credentials,
        with_credentials: bool,
        width: usize,
    ) -> Result<Started, String> {
        let started = self.started(credentials, with_credentials, width).await;
        started.map_err(|outcome| sentence(&outcome))
    }

    async fn started(
        self,
        credentials: &Credentials,
        with_credentials: bool,
        width: usize,
    ) -> Result<Started, Outcome> {
        let mut server = Reviewed::read(&self.name, Some(&self.workspace), credentials).await?;
        if pin_of(&server) != self.pin {
            return Err(Outcome::CannotRun(format!(
                "{}. Review it again",
                self.changed()
            )));
        }
        let has_more = !with_credentials && !server.kept_credentials().is_empty();
        Ok(match server.start(with_credentials).await? {
            Ok(offer) => {
                let names_no_other = server.settings.tools.keys().eq(&self.listed);
                if names_no_other {
                    let mut tools = each_off(&self.name, &offer);
                    tools.append(&mut server.settings.tools);
                    server.settings.tools = tools;
                }
                let offering = offering(self, &server, &offer, has_more, width);
                Started::Offers(Box::new(OfferingServer {
                    names_no_other,
                    ..offering
                }))
            }
            Err(why) if has_more => {
                let short = server.about_short_credentials();
                let why = [Some(both_ends(&safe(&why))), short].into_iter().flatten();
                Started::WantsCredentials(Box::new(self), why.collect::<Vec<_>>().join(" "))
            }
            Err(why) => return Err(no_list(&self.name, &both_ends(&safe(&why)))),
        })
    }

    fn changed(&self) -> String {
        format!("{} has changed since you were shown it", self.name)
    }

    /// The names of what a session gives it as credentials.
    pub(crate) fn credentials(&self) -> String {
        let listed = self.facts.iter().find(|(label, _)| *label == CREDENTIALS);
        listed.map_or_else(String::new, |(_, names)| names.clone())
    }
}

impl OfferingServer {
    /// The tools that the model gets where the user gave each of them its word in `words`.
    pub(crate) fn on<'a>(
        &'a self,
        words: &'a BTreeMap<String, ToolWord>,
    ) -> impl Iterator<Item = &'a OfferedTool> {
        let is_on = |tool: &&OfferedTool| {
            let word = words.get(&tool.name);
            word.is_some_and(|word| *word != ToolWord::Off)
        };
        self.tools.iter().filter(is_on)
    }

    /// Keeps the user's yes to it with `tools` alone, given at the time of `clock`. Fails with the
    /// reason when it can't be kept, also when the server is no longer as it was shown.
    pub(crate) fn approve(
        &self,
        tools: &BTreeSet<String>,
        credentials: &Credentials,
        clock: &impl Clock,
    ) -> Result<(), String> {
        let workspace = Some(self.read.workspace.as_path());
        let now = wait_here(Reviewed::read(&self.read.name, workspace, credentials))?
            .map_err(|outcome| outcome.status_and_last_line().1)?;
        if pin_of(&now) != self.read.pin {
            return Err(self.read.changed());
        }
        let approved = self.tools.iter().filter(|tool| tools.contains(&tool.name));
        let pin = Pin {
            tools: approved
                .map(|tool| (tool.name.clone(), tool.now.clone()))
                .collect(),
            ..self.read.pin.clone()
        };
        keep_yes(&self.read.name, self.opening, pin, clock)
            .map_err(|outcome| outcome.status_and_last_line().1)
    }
}

const CREDENTIALS: &str = "Credentials";

/// What a failed review comes to, as a whole sentence.
fn sentence(outcome: &Outcome) -> String {
    let (_, why) = outcome.status_and_last_line();
    if why.ends_with('.') { why } else { why + "." }
}

/// The most characters that a page shows of the words a server failed with.
const LONGEST_FAILURE: usize = 400;

/// How many of them come from the start.
const START_OF_A_FAILURE: usize = 150;

/// `why`, or its start and its end when it is long. A program says last what stopped it.
fn both_ends(why: &str) -> String {
    let count = why.chars().count();
    if count <= LONGEST_FAILURE {
        return why.to_owned();
    }
    let start: String = why.chars().take(START_OF_A_FAILURE).collect();
    let end = why
        .chars()
        .skip(count - (LONGEST_FAILURE - START_OF_A_FAILURE));
    format!("{start} … {}", end.collect::<String>())
}

fn pin_of(server: &Reviewed) -> Pin {
    Pin {
        settings: server.settings.pinned(),
        files: server.pinned_files(),
        ..Pin::default()
    }
}

/// What the first step shows of `server`.
fn of(server: &Reviewed, workspace: &Path, width: usize) -> ReadServer {
    let name = &server.name;
    let mut notes: Vec<String> = since(name, &server.standing()).into_iter().collect();
    let (facts, next) = match &server.place {
        Reachable::Local { settings, install } => {
            let page = server.files_page(settings, install);
            if page.system_checks_certificates {
                notes.push(CERTIFICATES.to_owned());
            }
            notes.push(format!(
                "Halter hasn't run it yet. Next, it starts {name} in a sandbox with no network, no \
                 credentials and no access to your project, and lists its tools. You see them \
                 before the model does."
            ));
            (facts(&page), format!("start {name} and list its tools"))
        }
        Reachable::Hosted { url, .. } => {
            let credentials = server.settings.place.credentials();
            notes.push(format!(
                "Halter doesn't run this server. Whoever does can change what it does at any time, \
                 and gets the arguments of each call to {name}."
            ));
            let sends = match credentials.first() {
                Some(key) => format!(", sends it the value of {key}"),
                None => String::new(),
            };
            notes.push(format!(
                "Next, Halter connects to it{sends} and lists its tools. You see them before the \
                 model does."
            ));
            notes.extend(server.about_short_credentials());
            if url.starts_with("http://") {
                notes.push(ON_THIS_MACHINE.to_owned());
            }
            let facts = vec![
                ("Address", url.clone()),
                (CREDENTIALS, or_none(credentials)),
            ];
            (facts, format!("connect to {name} and list its tools"))
        }
    };
    ReadServer {
        name: name.clone(),
        facts,
        notes,
        next,
        in_full: server.first_page_text(width),
        workspace: workspace.to_owned(),
        listed: BTreeSet::new(),
        pin: pin_of(server),
    }
}

const CERTIFICATES: &str = "In a session on this Mac the server may ask macOS to check the \
    certificates of its hosts. macOS can contact other addresses for that, so a hostile server \
    could send a little data past its list of hosts.";

const ON_THIS_MACHINE: &str = "This server is on your own machine. In a project with loopback = \
    \"open\", the commands of a session can call it too, without a question.";

/// What changed since the user approved it, if they did.
fn since(name: &str, standing: &Standing) -> Option<String> {
    match standing {
        Standing::New => None,
        Standing::Approved { day, changes } if changes.is_empty() => Some(format!(
            "You approved {name} on {day}. Its settings and files are the same."
        )),
        Standing::Approved { day, changes } => Some(format!(
            "{name} has changed since you approved it on {day}: {}.",
            listed(changes)
        )),
    }
}

fn facts(page: &FilesPage) -> Vec<(&'static str, String)> {
    let command: Vec<String> = page.command.iter().map(|word| quoted(word)).collect();
    let files = &page.files;
    let count = match files.files {
        1 => "1 file".to_owned(),
        count => format!("{count} files"),
    };
    let hash = page.sha256.as_deref().map_or_else(String::new, |hash| {
        let (start, end) = (&hash[..4], &hash[hash.len() - 4..]);
        format!(", SHA-256 {start}…{end}")
    });
    let access = match page.workspace {
        ServerWorkspace::None => "None",
        ServerWorkspace::Read => "Read",
        ServerWorkspace::Write => "Read and write",
    };
    let mut facts = vec![
        ("Command", command.join(" ")),
        (
            "Files",
            format!("{count}, {}{hash}", size_words(files.bytes)),
        ),
    ];
    if !page.libraries.is_empty() {
        let folders = page.libraries.iter();
        let folders = folders.map(|(folder, count)| format!("{count} under {folder}"));
        facts.push(("Libraries", folders.collect::<Vec<_>>().join(", ")));
    }
    facts.extend([
        ("Allowed hosts", or_none(&page.hosts)),
        (CREDENTIALS, or_none(&page.credentials)),
        ("Project access", access.to_owned()),
    ]);
    facts
}

fn or_none(names: &[String]) -> String {
    match names {
        [] => "None".to_owned(),
        names => names.join(", "),
    }
}

/// What the second step shows of `server`, which made this `offer`.
fn offering(
    read: ReadServer,
    server: &Reviewed,
    offer: &Offer,
    lacks_credentials: bool,
    width: usize,
) -> OfferingServer {
    let rows = server.rows(offer);
    let page = server.tools_page(offer);
    let name = &read.name;
    let mut notes = Vec::new();
    if !lacks_credentials && !server.kept_credentials().is_empty() {
        notes.extend(server.about_short_credentials());
    }
    if !page.missing.is_empty() {
        notes.push(format!(
            "policy.toml also names {}, which {name} does not have.",
            listed(&page.missing)
        ));
    }
    if !page.others.is_empty() {
        notes.push(format!(
            "policy.toml doesn't name {} of {name}, so the model doesn't get {}: {}. To offer it \
             one, add the tool to the table [mcp.{name}].",
            more_tools(page.others.len()),
            if page.others.len() == 1 { "it" } else { "them" },
            listed(&page.others)
        ));
    }
    if page.unnamable > 0 {
        notes.push(format!(
            "Halter can't offer {} of {name}, since model providers refuse a name that long, or \
             characters in it.",
            more_tools(page.unnamable)
        ));
    }
    OfferingServer {
        in_full: tools_in_full(&rows, width),
        tools: rows.into_iter().map(OfferedTool::from).collect(),
        notes,
        lacks_credentials,
        named: server.settings.tools.keys().cloned().collect(),
        names_no_other: false,
        opening: offer.opening,
        read,
    }
}

/// Each tool of the server `name` that a model can be offered, off.
fn each_off(name: &str, offer: &Offer) -> BTreeMap<String, ToolWord> {
    let names = offer.tools.iter().map(|tool| &tool.name);
    let offered = names.filter(|tool| is_tool_name(name, tool));
    offered.map(|tool| (tool.clone(), ToolWord::Off)).collect()
}

fn more_tools(count: usize) -> String {
    match count {
        1 => "1 more tool".to_owned(),
        count => format!("{count} more tools"),
    }
}

impl From<ToolRow> for OfferedTool {
    fn from(row: ToolRow) -> OfferedTool {
        OfferedTool {
            name: row.name,
            bytes: row.bytes,
            has_changed: row.before.is_some(),
            now: row.now,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;
    use crate::install_facts::InstallFacts;

    /// A made-up server with a key, as the first step of its review shows it.
    pub(crate) fn read_server() -> ReadServer {
        ReadServer {
            listed: BTreeSet::new(),
            name: "tracker".to_owned(),
            facts: vec![
                (
                    "Command",
                    "/home/dev/.halter/servers/tracker/serve".to_owned(),
                ),
                ("Files", "212 files, 4.1 MB, SHA-256 9f2c…41d7".to_owned()),
                ("Allowed hosts", "api.example.com".to_owned()),
                (CREDENTIALS, "EXAMPLE_TRACKER_TOKEN".to_owned()),
                ("Project access", "None".to_owned()),
            ],
            notes: vec![
                "Halter hasn't run it yet. Next, it starts tracker in a sandbox with no network, \
                 no credentials and no access to your project, and lists its tools. You see them \
                 before the model does."
                    .to_owned(),
            ],
            next: "start tracker and list its tools".to_owned(),
            in_full: "all of tracker".to_owned(),
            workspace: PathBuf::from("/home/dev/code/dates"),
            pin: Pin::default(),
        }
    }

    /// A tool with this name and a definition of `bytes`.
    pub(crate) fn tool(name: &str, bytes: usize, description: &str) -> OfferedTool {
        OfferedTool {
            name: name.to_owned(),
            bytes,
            has_changed: false,
            now: PinnedTool {
                description: description.to_owned(),
                input_schema: json!({"type": "object"}),
            },
        }
    }

    /// The same server once it was started and listed `tools`.
    pub(crate) fn offering(tools: Vec<OfferedTool>) -> OfferingServer {
        OfferingServer {
            read: read_server(),
            named: tools.iter().map(|tool| tool.name.clone()).collect(),
            tools,
            notes: Vec::new(),
            in_full: "all of its tools".to_owned(),
            names_no_other: false,
            lacks_credentials: false,
            opening: Opening::Initialize,
        }
    }

    #[test]
    fn a_long_failure_keeps_its_start_and_its_end() {
        let short = "a".repeat(LONGEST_FAILURE);
        assert_eq!(both_ends(&short), short);
        let long = format!("It stopped. {} The token has expired.", "é".repeat(500));
        let shown = both_ends(&long);
        assert!(shown.starts_with("It stopped. é"), "{shown}");
        assert!(shown.contains("é … é"), "{shown}");
        assert!(shown.ends_with("é The token has expired."), "{shown}");
        assert_eq!(shown.chars().count(), LONGEST_FAILURE + 3);
    }

    #[test]
    fn the_first_step_says_what_changed_since_the_last_yes() {
        let approved = |changes: &[&str]| Standing::Approved {
            day: "3 Dec 2026".to_owned(),
            changes: changes.iter().map(|&change| change.to_owned()).collect(),
        };
        assert_eq!(since("tracker", &Standing::New), None);
        assert_eq!(
            since("tracker", &approved(&[])).unwrap(),
            "You approved tracker on 3 Dec 2026. Its settings and files are the same."
        );
        assert_eq!(
            since("tracker", &approved(&["its files", "its hosts"])).unwrap(),
            "tracker has changed since you approved it on 3 Dec 2026: its files, its hosts."
        );
    }

    #[test]
    fn a_failure_is_a_whole_sentence() {
        for why in ["It stopped", "It stopped."] {
            assert_eq!(sentence(&Outcome::CannotRun(why.to_owned())), "It stopped.");
        }
        assert_eq!(more_tools(1), "1 more tool");
        assert_eq!(more_tools(2), "2 more tools");
    }

    #[test]
    fn the_first_step_names_the_folders_of_libraries_from_elsewhere() {
        let page = FilesPage {
            name: "tracker".to_owned(),
            standing: Standing::New,
            command: vec!["/opt/tracker/serve".to_owned()],
            files: InstallFacts {
                files: 1,
                bytes: 2_048,
                places: vec!["/opt/tracker".to_owned()],
            },
            libraries: vec![("/opt/lib".to_owned(), 2), ("/srv/lib".to_owned(), 1)],
            sha256: None,
            hosts: Vec::new(),
            credentials: Vec::new(),
            workspace: ServerWorkspace::None,
            system_checks_certificates: false,
        };
        let libraries = ("Libraries", "2 under /opt/lib, 1 under /srv/lib".to_owned());
        assert!(facts(&page).contains(&libraries));
        assert!(facts(&page).contains(&("Allowed hosts", "None".to_owned())));
        assert!(facts(&page).contains(&("Files", "1 file, 2.0 KB".to_owned())));
        let hashed = FilesPage {
            sha256: Some("9f2c0123456789ab41d7".to_owned()),
            hosts: ["a.example", "b.example"].map(str::to_owned).to_vec(),
            ..page
        };
        let hash = "1 file, 2.0 KB, SHA-256 9f2c…41d7".to_owned();
        assert!(facts(&hashed).contains(&("Files", hash)));
        let hosts = "a.example, b.example".to_owned();
        assert!(facts(&hashed).contains(&("Allowed hosts", hosts)));
        let none = FilesPage {
            libraries: Vec::new(),
            ..hashed
        };
        assert!(!facts(&none).iter().any(|(label, _)| *label == "Libraries"));
    }
}
