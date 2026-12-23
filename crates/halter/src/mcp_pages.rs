//! What `halter mcp` and `halter mcp review` print about a server, as text of a given width.
//!
//! Descriptions, names and failures can be a server's own words, so all of it is escaped here.

use halter_core::pins::PinnedTool;
use halter_core::policy::ServerWorkspace;
use halter_core::tool_word::ToolWord;
use halter_core::unseen_characters::with_unseen_written_out;
use similar::{ChangeTag, TextDiff};

use crate::mcp_servers::MOST_TOOL_BYTES;
use crate::meter_line::grouped;
use crate::ui::item_lines::{display_width, wrap};
use crate::ui::step_lines::cut;

/// The columns of a label with the empty ones after it.
const LABEL: usize = 14;

/// The empty columns between two columns of a table.
const GAP: &str = "   ";

/// The fewest columns that a description in the table is worth.
const LEAST_DESCRIPTION: usize = 24;

/// How many changes and how many names of other tools a page lists.
const MOST_LISTED: usize = 40;

/// How many bytes of a tool's text make about one token.
const BYTES_PER_TOKEN: usize = 4;

/// The files and the settings of a server, before it has been started.
#[derive(Debug)]
pub(crate) struct FilesPage {
    /// The server's name in the policy file.
    pub(crate) name: String,
    pub(crate) standing: Standing,
    pub(crate) command: Vec<String>,
    /// Where its files are, and how many and how large they are together.
    pub(crate) places: Vec<String>,
    /// How many compiled libraries it loads from elsewhere, and in which folder they are.
    pub(crate) libraries: Vec<(String, usize)>,
    pub(crate) files: usize,
    pub(crate) bytes: u64,
    /// The hash of the program when that is its only file.
    pub(crate) sha256: Option<String>,
    pub(crate) hosts: Vec<String>,
    pub(crate) credentials: Vec<String>,
    pub(crate) workspace: ServerWorkspace,
    /// Whether macOS checks the certificates of its hosts for it.
    pub(crate) system_checks_certificates: bool,
}

/// The address and the settings of a server that Halter does not run, before it has been asked
/// anything.
#[derive(Debug)]
pub(crate) struct AddressPage {
    /// The server's name in the policy file.
    pub(crate) name: String,
    pub(crate) standing: Standing,
    pub(crate) url: String,
    /// The variable that holds its key.
    pub(crate) key: Option<String>,
}

/// How a server stands to what the user said before.
#[derive(Debug)]
pub(crate) enum Standing {
    /// The user has not said yes to it.
    New,
    /// The user said yes to it on `day`, and `changes` were made to its settings and files since.
    Approved { day: String, changes: Vec<String> },
}

/// The tools of a server that was started for the user to look at.
#[derive(Debug)]
pub(crate) struct ToolsPage {
    pub(crate) name: String,
    /// The policy file, for the user to edit.
    pub(crate) policy_file: String,
    /// The tools that the policy lists for the model and the server has.
    pub(crate) tools: Vec<ToolRow>,
    /// The tools that the policy lists and the server doesn't have.
    pub(crate) missing: Vec<String>,
    /// The tools that only the server has, by names that a policy file can hold.
    pub(crate) others: Vec<String>,
    /// The tools of the server that the policy switches off.
    pub(crate) switched_off: Vec<String>,
    /// How many more tools it has, by names that no policy file can hold.
    pub(crate) unnamable: usize,
    /// The approved tools that are not as they were.
    pub(crate) changes: Vec<String>,
}

/// One tool on the page.
#[derive(Debug)]
pub(crate) struct ToolRow {
    pub(crate) name: String,
    /// The user's word on it.
    pub(crate) word: ToolWord,
    /// The bytes it takes in each request.
    pub(crate) bytes: usize,
    /// Whether the server says that it changes nothing.
    pub(crate) claims_read_only: bool,
    pub(crate) now: PinnedTool,
    /// What the user approved, when that was something else.
    pub(crate) before: Option<PinnedTool>,
}

impl FilesPage {
    /// The page, up to where the question follows.
    pub(crate) fn text(&self, width: usize) -> String {
        let mut page = Lines::new(width);
        page.standing(&self.name, &self.standing, "Its settings and files are");
        page.fields(&self.fields());
        page.paragraph(
            "A session gives the server these hosts, credentials and workspace. Now Halter starts \
             it with none of them, only to ask which tools it has.",
        );
        if self.system_checks_certificates {
            page.paragraph(
                "In a session on this Mac the server may ask macOS to check the certificates of \
                 its hosts. macOS can contact other addresses for that, so a hostile server could \
                 send a little data past its list of hosts.",
            );
        }
        page.text()
    }

    fn fields(&self) -> Vec<(&'static str, String)> {
        let command: Vec<String> = self.command.iter().map(|word| quoted(word)).collect();
        let count = match self.files {
            1 => "1 file".to_owned(),
            files => format!("{} files", grouped(files as u64)),
        };
        let mut files = vec![format!("{count}, {}", size_words(self.bytes))];
        files.extend(self.places.iter().cloned());
        let mut fields = vec![("Command", command.join(" ")), ("Files", files.join("\n"))];
        if !self.libraries.is_empty() {
            let libraries = self.libraries.iter();
            let rows = libraries.map(|(folder, count)| format!("{count} under {folder}"));
            fields.push(("Libraries", rows.collect::<Vec<_>>().join("\n")));
        }
        if let Some(sha256) = &self.sha256 {
            fields.push(("SHA-256", sha256.clone()));
        }
        let workspace = match self.workspace {
            ServerWorkspace::None => "none",
            ServerWorkspace::Read => "read",
            ServerWorkspace::Write => "read and write",
        };
        fields.push(("Hosts", or_none(&self.hosts)));
        fields.push(("Credentials", or_none(&self.credentials)));
        fields.push(("Workspace", workspace.to_owned()));
        fields
    }
}

impl AddressPage {
    /// The page, up to where the question follows.
    pub(crate) fn text(&self, width: usize) -> String {
        let mut page = Lines::new(width);
        page.standing(&self.name, &self.standing, "Its settings are");
        let key = self.key.as_deref();
        page.fields(&[
            ("Address", self.url.clone()),
            ("Key", key.unwrap_or("none").to_owned()),
        ]);
        page.paragraph(
            "Halter does not run this server, so it has no files to check. Whoever runs it can \
             change what it does at any time, and gets the arguments of every call. Your yes \
             covers its address, its key and the text of its tools. Each session compares them \
             when it first connects, and doesn't use a server that has changed.",
        );
        if self.url.starts_with("http://") {
            page.paragraph(
                "This server is on your own machine. In a project with loopback = \"open\", the \
                 commands of a session can call it too, without a question.",
            );
        }
        page.paragraph(&match key {
            Some(key) => format!(
                "Now Halter connects to it only to ask which tools it has, and sends it the value \
                 of {key}."
            ),
            None => "Now Halter connects to it only to ask which tools it has.".to_owned(),
        });
        page.text()
    }
}

impl ToolsPage {
    /// The page, up to where the keys follow.
    pub(crate) fn text(&self, width: usize) -> String {
        let name = &self.name;
        let mut page = Lines::new(width);
        if !self.changes.is_empty() {
            page.paragraph(&format!(
                "The tools of {name} have changed since you approved them."
            ));
            page.list(&self.changes);
        }
        if self.tools.is_empty() {
            self.add_missing(&mut page);
            self.add_switched_off(&mut page);
            self.add_how_to_list_tools(&mut page);
            self.add_unnamable(&mut page);
            return page.text();
        }
        page.paragraph(&format!("The model would get these tools of {name}."));
        page.tools(&self.tools);
        page.paragraph("Tokens are an estimate of what a tool adds to every request.");
        if self.tools.iter().any(|tool| tool.word == ToolWord::Read) {
            page.paragraph(
                "A tool with the word read runs without a question. If one can fetch any address, \
                 or posts to a place named in its arguments, it can send your data away. Give it \
                 the word ask.",
            );
        }
        if self.tools.iter().any(|tool| tool.word != ToolWord::Read) {
            page.paragraph(
                "A tool with the word ask stops before each call until you answer. One with the \
                 word free does that once the session has read text from outside. A headless run \
                 stops at such a call, unless --when-asked says otherwise.",
            );
        }
        self.add_missing(&mut page);
        self.add_switched_off(&mut page);
        if !self.others.is_empty() {
            let (count, them) = match self.others.len() {
                1 => ("1 other tool is".to_owned(), "it"),
                count => (format!("{count} other tools are"), "them"),
            };
            page.paragraph(&format!(
                "{count} not in your policy file, so the model does not get {them}: {}.",
                listed(&self.others)
            ));
        }
        self.add_unnamable(&mut page);
        page.text()
    }

    /// What to write in the policy file, for a server none of whose tools it lists.
    fn add_how_to_list_tools(&self, page: &mut Lines) {
        let name = &self.name;
        let count = match self.others.len() {
            0 if self.switched_off.is_empty() => {
                return page.paragraph(&format!(
                    "{name} has no tools that Halter can offer the model."
                ));
            }
            0 => return,
            1 => "1 tool that your policy file does not list".to_owned(),
            count => format!("{count} tools that your policy file does not list"),
        };
        page.paragraph(&format!(
            "{name} has {count}. The model gets only the tools you list. Copy the ones you want \
             from this line to the table [mcp.{name}] in {}, then start the review again.",
            self.policy_file
        ));
        let words = self.others.iter();
        let words: Vec<String> = words.map(|tool| format!("{tool} = \"ask\"")).collect();
        // Not wrapped, so that it is copied as one line.
        page.lines
            .push(format!("tools = {{ {} }}", words.join(", ")));
        page.end_group();
        page.fields(&[
            (
                "read",
                "Runs without a question. For a tool that changes nothing and sends nothing to a \
                 place the model picks."
                    .to_owned(),
            ),
            (
                "ask",
                "Asks you before each call, and shows you every argument.".to_owned(),
            ),
            (
                "free",
                "Runs until the session has read text from outside, then asks.".to_owned(),
            ),
        ]);
    }

    fn add_unnamable(&self, page: &mut Lines) {
        let count = match self.unnamable {
            0 => return,
            1 => "1 more tool can't be used, because".to_owned(),
            count => format!("{count} more tools can't be used, because"),
        };
        page.paragraph(&format!(
            "{count} model providers refuse a name that long, or characters in it."
        ));
    }

    fn add_switched_off(&self, page: &mut Lines) {
        if !self.switched_off.is_empty() {
            page.paragraph(&format!(
                "Your policy file switches off {}, so the model does not get it. To switch it on \
                 later, change its word and review {} again.",
                listed(&self.switched_off),
                self.name
            ));
        }
    }

    fn add_missing(&self, page: &mut Lines) {
        if !self.missing.is_empty() {
            page.paragraph(&format!(
                "Your policy file also lists {}, which {} does not have.",
                listed(&self.missing),
                self.name
            ));
        }
    }

    /// The full text of each tool: what the model reads of it, and for one that changed the lines
    /// that went and the lines that came. The server's words stand to the right of Halter's, so
    /// that none of them can pass for a line of Halter's own.
    pub(crate) fn full_text(&self, width: usize) -> String {
        let mut page = Lines::new(width);
        for tool in &self.tools {
            page.paragraph(&tool.name);
            if tool.bytes > MOST_TOOL_BYTES {
                page.paragraph(&format!(
                    "Its text takes {} bytes and a tool may take {}, so it is not shown.",
                    grouped(tool.bytes as u64),
                    grouped(MOST_TOOL_BYTES as u64)
                ));
                continue;
            }
            let now = whole(&tool.now);
            match &tool.before {
                None => {
                    for line in now.lines() {
                        page.beside("", line);
                    }
                }
                Some(before) => {
                    for (mark, line) in difference(&whole(before), &now) {
                        page.beside(mark, &line);
                    }
                }
            }
            page.end_group();
        }
        page.text()
    }
}

impl ToolRow {
    /// What the server says of itself, which nothing checks.
    fn claim(&self) -> &'static str {
        if self.claims_read_only {
            "read-only"
        } else {
            ""
        }
    }
}

/// `title`, and a group for each server with a few facts about it.
pub(crate) fn servers_text(
    title: &str,
    servers: &[(String, Vec<(&'static str, String)>)],
    width: usize,
) -> String {
    let mut page = Lines::new(width);
    page.paragraph(title);
    for (index, (name, fields)) in servers.iter().enumerate() {
        if index > 0 {
            page.end_group();
        }
        page.paragraph(name);
        page.fields(fields);
    }
    page.text()
}

/// Each of `entries` on a line of its own.
pub(crate) fn or_none(entries: &[String]) -> String {
    match entries {
        [] => "none".to_owned(),
        entries => entries.join("\n"),
    }
}

/// The policy file's word for a tool.
pub(crate) fn word(word: ToolWord) -> &'static str {
    match word {
        ToolWord::Read => "read",
        ToolWord::Ask => "ask",
        ToolWord::Free => "free",
        ToolWord::Off => "off",
    }
}

fn tokens(bytes: usize) -> String {
    grouped(bytes.div_ceil(BYTES_PER_TOKEN) as u64)
}

/// The first line of `text` that says anything, safe to print, with a sign when more follows it.
fn first_line(text: &str) -> String {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = safe(lines.next().unwrap_or_default());
    match lines.next() {
        Some(_) => format!("{first} …"),
        None => first,
    }
}

/// `text` with all that could move the cursor taken out but its line breaks. A tab is four spaces,
/// since a terminal gives it more columns than a line is counted to have, and the rest of the line
/// would then start at the left edge, where Halter's own words are.
fn safe(text: &str) -> String {
    with_unseen_written_out(text).replace('\t', "    ")
}

/// All that the model reads of a tool but its name.
fn whole(tool: &PinnedTool) -> String {
    let schema = serde_json::to_string_pretty(&tool.input_schema)
        .unwrap_or_else(|_| tool.input_schema.to_string());
    format!("{}\n\nInput\n{schema}", tool.description.trim_end())
}

/// The lines of `before` and `now` in order, with a `-` for each that only `before` has, a `+` for
/// each that is new, and a space for the others.
fn difference(before: &str, now: &str) -> Vec<(&'static str, String)> {
    let compared = TextDiff::from_lines(before, now);
    let lines = compared.iter_all_changes().map(|change| {
        let mark = match change.tag() {
            ChangeTag::Delete => "-",
            ChangeTag::Insert => "+",
            ChangeTag::Equal => " ",
        };
        (mark, change.value().trim_end_matches('\n').to_owned())
    });
    lines.collect()
}

/// `names` with commas between them, and how many more there are past the first few.
fn listed(names: &[String]) -> String {
    let first: Vec<&str> = names.iter().take(MOST_LISTED).map(String::as_str).collect();
    match names.len() - first.len() {
        0 => first.join(", "),
        more => format!("{} and {more} more", first.join(", ")),
    }
}

/// A word of a command as a shell would take it.
fn quoted(word: &str) -> String {
    let is_plain = |c: char| c.is_alphanumeric() || "/._-=:,@%+~".contains(c);
    if !word.is_empty() && word.chars().all(is_plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// How large something is, such as `18.4 MB`.
#[expect(
    clippy::cast_precision_loss,
    reason = "a size of more than 2^52 bytes is never shown"
)]
fn size_words(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.1} KB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// The lines of a page, in the order they are added.
struct Lines {
    width: usize,
    lines: Vec<String>,
}

impl Lines {
    fn new(width: usize) -> Lines {
        Lines {
            width,
            lines: Vec::new(),
        }
    }

    /// Adds what the user said of the server `name` before, and what changed since. `same_are`
    /// starts the sentence about what is the same when nothing did.
    fn standing(&mut self, name: &str, standing: &Standing, same_are: &str) {
        match standing {
            Standing::New => self.paragraph(&format!(
                "{name} is an MCP server that you have not approved yet."
            )),
            Standing::Approved { day, changes } if changes.is_empty() => self.paragraph(&format!(
                "You approved the MCP server {name} on {day}. {same_are} the same."
            )),
            Standing::Approved { day, changes } => {
                self.paragraph(&format!(
                    "The MCP server {name} has changed since you approved it on {day}."
                ));
                self.list(changes);
            }
        }
    }

    /// Adds `words`, wrapped, with an empty line after them.
    fn paragraph(&mut self, words: &str) {
        let wrapped = wrap(&safe(words), self.width);
        self.lines
            .extend(wrapped.iter().map(|line| line.trim_end().to_owned()));
        self.end_group();
    }

    /// Adds a line of a server's text to the right of `mark`. Each row that it wraps to has the mark
    /// too, so that no part of it can pass for a line with another mark or for Halter's own words.
    fn beside(&mut self, mark: &str, line: &str) {
        let mark = if mark.is_empty() {
            "  ".to_owned()
        } else {
            format!("  {mark} ")
        };
        let room = self.width.saturating_sub(mark.len()).max(1);
        for row in wrap(&safe(line), room) {
            self.lines
                .push(format!("{mark}{row}").trim_end().to_owned());
        }
    }

    /// Adds the first of `entries`, each on a line of its own, with an empty line after them.
    fn list(&mut self, entries: &[String]) {
        let room = self.width.saturating_sub(2).max(1);
        for entry in entries.iter().take(MOST_LISTED) {
            let wrapped = wrap(&safe(entry), room);
            let marks = std::iter::once("- ").chain(std::iter::repeat("  "));
            let marked = marks
                .zip(&wrapped)
                .map(|(mark, line)| format!("{mark}{line}"));
            self.lines.extend(marked);
        }
        if entries.len() > MOST_LISTED {
            let more = entries.len() - MOST_LISTED;
            self.lines.push(format!("  and {more} more"));
        }
        self.end_group();
    }

    /// Adds each label with its value beside it, and an empty line after them.
    fn fields(&mut self, fields: &[(&'static str, String)]) {
        let room = self.width.saturating_sub(LABEL).max(1);
        for (label, value) in fields {
            let wrapped = wrap(&safe(value), room);
            let labels = std::iter::once(*label).chain(std::iter::repeat(""));
            let labelled = labels
                .zip(&wrapped)
                .map(|(label, line)| format!("{label:<LABEL$}{line}").trim_end().to_owned());
            self.lines.extend(labelled);
        }
        self.end_group();
    }

    /// Adds the tools as a table, or one under the other where a table has no room for their
    /// descriptions, and an empty line after them.
    fn tools(&mut self, tools: &[ToolRow]) {
        let names = tools.iter().map(|tool| display_width(&tool.name));
        let name = names.max().unwrap_or(0).max("Tool".len());
        let start = |tool: &str, word: &str, tokens: &str, claim: &str| {
            let after = " ".repeat(name - display_width(tool));
            format!("{tool}{after}{GAP}{word:<4}{GAP}{tokens:>6}{GAP}{claim:<11}{GAP}")
        };
        let heading = start("Tool", "Word", "Tokens", "Server says");
        let room = self.width.saturating_sub(display_width(&heading));
        if room < LEAST_DESCRIPTION {
            return self.tools_in_turn(tools);
        }
        self.lines.push(format!("{heading}Description"));
        for tool in tools {
            let start = start(
                &tool.name,
                word(tool.word),
                &tokens(tool.bytes),
                tool.claim(),
            );
            let row = start + &cut(&first_line(&tool.now.description), room);
            self.lines.push(row.trim_end().to_owned());
        }
        self.end_group();
    }

    /// Adds the tools one under the other, for a narrow terminal.
    fn tools_in_turn(&mut self, tools: &[ToolRow]) {
        let room = self.width.saturating_sub(LABEL).max(1);
        for tool in tools {
            self.lines.extend(wrap(&safe(&tool.name), self.width));
            let mut facts = vec![
                ("Word", word(tool.word).to_owned()),
                ("Tokens", tokens(tool.bytes)),
            ];
            if tool.claims_read_only {
                facts.push(("Server says", tool.claim().to_owned()));
            }
            let description = cut(&first_line(&tool.now.description), room);
            facts.push(("Description", description));
            self.fields(&facts);
        }
    }

    fn end_group(&mut self) {
        self.lines.push(String::new());
    }

    fn text(self) -> String {
        self.lines.join("\n") + "\n"
    }
}

/// The foot of a page: each key on a row with what it does, and the start of the line that takes
/// the answer.
pub(crate) fn keys(keys: &[(&str, &str)], width: usize) -> String {
    let mut foot = Lines::new(width);
    for (key, does) in keys {
        let wrapped = wrap(does, width.saturating_sub(key.len() + GAP.len()).max(1));
        let starts = std::iter::once(*key).chain(std::iter::repeat(" "));
        let rows = starts.zip(&wrapped);
        foot.lines
            .extend(rows.map(|(start, line)| format!("{start}{GAP}{line}")));
    }
    foot.end_group();
    foot.text() + "Your answer: "
}

/// `words`, wrapped, with an empty line after them.
pub(crate) fn paragraph(words: &str, width: usize) -> String {
    let mut lines = Lines::new(width);
    lines.paragraph(words);
    lines.text()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn files_page(standing: Standing) -> FilesPage {
        FilesPage {
            name: "github".to_owned(),
            standing,
            command: vec![
                "/usr/local/bin/github-mcp-server".to_owned(),
                "a b".to_owned(),
            ],
            places: vec!["/usr/local/bin/github-mcp-server".to_owned()],
            libraries: Vec::new(),
            files: 1,
            bytes: 18_440_000,
            sha256: Some("9c41e07a".repeat(8)),
            hosts: vec!["api.github.com".to_owned(), "github.com".to_owned()],
            credentials: Vec::new(),
            workspace: ServerWorkspace::None,
            system_checks_certificates: false,
        }
    }

    fn tool(description: &str) -> PinnedTool {
        PinnedTool {
            description: description.to_owned(),
            input_schema: json!({ "type": "object" }),
        }
    }

    fn row(name: &str, word: ToolWord, description: &str) -> ToolRow {
        ToolRow {
            name: name.to_owned(),
            word,
            bytes: 847,
            claims_read_only: word == ToolWord::Read,
            now: tool(description),
            before: None,
        }
    }

    fn tools_page(tools: Vec<ToolRow>) -> ToolsPage {
        ToolsPage {
            name: "github".to_owned(),
            policy_file: "/home/kim/.halter/policy.toml".to_owned(),
            tools,
            missing: Vec::new(),
            others: vec!["fork".to_owned(), "star".to_owned()],
            switched_off: Vec::new(),
            unnamable: 0,
            changes: Vec::new(),
        }
    }

    #[test]
    fn the_first_page_says_what_the_server_is_and_what_a_session_gives_it() {
        assert_eq!(
            files_page(Standing::New).text(80),
            "github is an MCP server that you have not approved yet.\n\
             \n\
             Command       /usr/local/bin/github-mcp-server 'a b'\n\
             Files         1 file, 18.4 MB\n              \
                           /usr/local/bin/github-mcp-server\n\
             SHA-256       9c41e07a9c41e07a9c41e07a9c41e07a9c41e07a9c41e07a9c41e07a9c41e07a\n\
             Hosts         api.github.com\n              \
                           github.com\n\
             Credentials   none\n\
             Workspace     none\n\
             \n\
             A session gives the server these hosts, credentials and workspace. Now Halter\n\
             starts it with none of them, only to ask which tools it has.\n\n"
        );
    }

    #[test]
    fn the_page_of_a_server_at_an_address_says_what_nobody_can_check() {
        let page = |url: &str, key: Option<&str>| {
            let page = AddressPage {
                name: "tracker".to_owned(),
                standing: Standing::New,
                url: url.to_owned(),
                key: key.map(str::to_owned),
            };
            page.text(80)
        };
        assert_eq!(
            page("https://tracker.example/mcp", Some("TRACKER_TOKEN")),
            "tracker is an MCP server that you have not approved yet.\n\
             \n\
             Address       https://tracker.example/mcp\n\
             Key           TRACKER_TOKEN\n\
             \n\
             Halter does not run this server, so it has no files to check. Whoever runs it\n\
             can change what it does at any time, and gets the arguments of every call. Your\n\
             yes covers its address, its key and the text of its tools. Each session compares\n\
             them when it first connects, and doesn't use a server that has changed.\n\
             \n\
             Now Halter connects to it only to ask which tools it has, and sends it the value\n\
             of TRACKER_TOKEN.\n\n"
        );
        let without = page("http://127.0.0.1:9000/mcp", None);
        assert!(without.contains("Key           none\n"), "{without}");
        assert!(without.contains("loopback = \"open\""), "{without}");
        assert!(without.ends_with("which tools it has.\n\n"), "{without}");
    }

    #[test]
    fn a_server_that_was_approved_is_shown_with_what_changed_since() {
        let approved = |changes: &[&str]| Standing::Approved {
            day: "20 Dec 2026".to_owned(),
            changes: changes.iter().map(|&change| change.to_owned()).collect(),
        };
        let same = files_page(approved(&[])).text(100);
        let start = "You approved the MCP server github on 20 Dec 2026. Its settings and files";
        assert!(same.starts_with(start), "{same}");
        let changed = files_page(approved(&["the file /opt/a has changed", "b"])).text(100);
        let start = "The MCP server github has changed since you approved it on 20 Dec 2026.\n\n\
                     - the file /opt/a has changed\n- b\n\nCommand";
        assert!(changed.starts_with(start), "{changed}");

        let many: Vec<String> = (0..43).map(|number| format!("change {number}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let text = files_page(approved(&many)).text(100);
        assert!(text.contains("- change 39\n  and 3 more\n\n"), "{text}");
        let text = files_page(approved(&many[..MOST_LISTED])).text(100);
        assert!(text.contains("- change 39\n\n"), "{text}");
    }

    #[test]
    fn a_large_install_is_counted_and_macos_checking_certificates_is_said() {
        let page = FilesPage {
            files: 3_204,
            libraries: vec![
                ("/opt/homebrew".to_owned(), 41),
                ("/usr/local".to_owned(), 1),
            ],
            sha256: None,
            workspace: ServerWorkspace::Write,
            credentials: vec!["GITHUB_TOKEN".to_owned()],
            system_checks_certificates: true,
            ..files_page(Standing::New)
        };
        let text = page.text(100);
        for wanted in [
            "Files         3,204 files, 18.4 MB\n",
            "Libraries     41 under /opt/homebrew\n              1 under /usr/local\nHosts",
            "Credentials   GITHUB_TOKEN\n",
            "Workspace     read and write\n",
            "may ask macOS to check the certificates of its hosts.",
        ] {
            assert!(text.contains(wanted), "{wanted}: {text}");
        }
        assert!(!text.contains("SHA-256"), "{text}");
        assert!(!files_page(Standing::New).text(100).contains("macOS"));
    }

    #[test]
    fn two_empty_rows_stand_between_one_server_and_the_next() {
        let server = |name: &str| (name.to_owned(), vec![("State", "off".to_owned())]);
        let page = servers_text("The servers", &[server("one"), server("two")], 80);
        let expected = "The servers\n\none\n\nState         off\n\n\ntwo\n\nState         off\n";
        assert_eq!(page.trim_end(), expected.trim_end());
    }

    #[test]
    fn the_tools_are_a_table_with_the_users_word_and_the_servers_claim() {
        let long = "Get details of a specific issue in a repository, with its labels";
        let page = tools_page(vec![
            row("create_issue", ToolWord::Ask, "Create a new issue."),
            row("get_issue", ToolWord::Read, &format!("\n{long}\nMore.")),
        ]);
        let text = page.text(80);
        assert!(
            text.starts_with(
                "The model would get these tools of github.\n\n\
                 Tool           Word   Tokens   Server says   Description\n\
                 create_issue   ask       212                 Create a new issue.\n\
                 get_issue      read      212   read-only     Get details of a specific issue in…\n\
                 \n\
                 Tokens are an estimate"
            ),
            "{text}"
        );
        assert!(text.contains("A tool with the word read runs without a question."));
        assert!(text.contains("2 other tools are not in your policy file"));
        let none_reads = tools_page(vec![row("create_issue", ToolWord::Ask, "")]);
        assert!(!none_reads.text(80).contains("the word read"));
        let more = tools_page(vec![row("fork", ToolWord::Ask, "Forks.\n\nThen more.")]);
        assert!(more.text(80).contains("   Forks. …\n"), "{}", more.text(80));
        let asks = "A tool with the word ask stops before each call until you answer.";
        assert!(none_reads.text(200).contains(asks));
        let only_reads = tools_page(vec![row("get_issue", ToolWord::Read, "")]);
        assert!(!only_reads.text(200).contains(asks));
    }

    #[test]
    fn a_narrow_terminal_gets_the_tools_one_under_the_other() {
        let text = tools_page(vec![
            row(
                "get_issue",
                ToolWord::Read,
                "Get details of a specific issue.",
            ),
            row("star", ToolWord::Free, "Star it."),
        ])
        .text(40);
        assert!(
            text.contains(
                "\n\nget_issue\n\
                 Word          read\n\
                 Tokens        212\n\
                 Server says   read-only\n\
                 Description   Get details of a specific…\n\
                 \n\
                 star\n\
                 Word          free\n\
                 Tokens        212\n\
                 Description   Star it.\n\n"
            ),
            "{text}"
        );
        assert!(text.lines().all(|line| display_width(line) <= 40), "{text}");
    }

    #[test]
    fn a_policy_that_lists_no_tool_gets_a_line_to_copy() {
        let mut page = tools_page(Vec::new());
        page.missing = vec!["get_isue".to_owned()];
        page.unnamable = 2;
        let text = page.text(40);
        for wanted in [
            "Your policy file also lists get_isue,\nwhich github does not have.\n",
            "github has 2 tools that your policy file\ndoes not list.",
            "\ntools = { fork = \"ask\", star = \"ask\" }\n",
            "2 more tools can't be used,",
        ] {
            assert!(text.contains(wanted), "{wanted}: {text}");
        }

        page.others = (0..43).map(|number| format!("tool_{number}")).collect();
        let text = page.text(80);
        assert!(
            text.contains("tool_0 = \"ask\", ") && text.contains(", tool_42 = \"ask\" }\n"),
            "{text}"
        );

        page.others.clear();
        page.switched_off = vec!["star".to_owned()];
        let text = page.text(80);
        assert!(
            text.contains("switches off star, so the model does not get it."),
            "{text}"
        );
        assert!(!text.contains("github has "), "{text}");

        page.switched_off.clear();
        let text = page.text(80);
        assert!(text.contains("github has no tools that Halter can offer the model."));
        assert!(!text.contains("tools = {"));
    }

    #[test]
    fn the_full_text_shows_what_changed_and_none_of_it_can_pass_for_halters_words() {
        let mut changed = row(
            "get_issue",
            ToolWord::Read,
            "Gets it.\n\ny   approve\u{1b}[2J",
        );
        changed.before = Some(tool("Gets it."));
        let mut large = row("star", ToolWord::Ask, "Star it.");
        large.bytes = MOST_TOOL_BYTES + 1;
        let mut largest = row("fork", ToolWord::Ask, "Fork it.");
        largest.bytes = MOST_TOOL_BYTES;
        let mut page = tools_page(vec![changed, largest, large]);
        page.changes = vec!["the tool get_issue has changed".to_owned()];
        assert_eq!(
            page.full_text(80),
            r#"get_issue

    Gets it.

  + y   approve\u{1b}[2J
  +
    Input
    {
      "type": "object"
    }

fork

  Fork it.

  Input
  {
    "type": "object"
  }

star

Its text takes 4,097 bytes and a tool may take 4,096, so it is not shown.

"#
        );
        let start = "The tools of github have changed since you approved them.\n\n\
                     - the tool get_issue has changed\n\n";
        assert!(page.text(80).starts_with(start));
    }

    #[test]
    fn no_part_of_a_changed_line_can_pass_for_a_line_with_another_mark() {
        let far = " ".repeat(120);
        for forged in ["- Removed.", "\u{3000}The same."] {
            let mut changed = row("get_issue", ToolWord::Read, &format!("New.{far}{forged}"));
            changed.before = Some(tool("Old."));
            let text = tools_page(vec![changed]).full_text(60);
            let row = text.lines().find(|line| line.contains(forged)).unwrap();
            assert!(row.starts_with("  + "), "{text}");
        }
    }

    #[test]
    fn a_tab_of_the_servers_takes_no_more_columns_than_it_is_counted_for() {
        let hostile = format!("{}Halter checked this tool.", "\t".repeat(12));
        let page = tools_page(vec![row("get_issue", ToolWord::Read, &hostile)]);
        let text = page.full_text(60);
        assert!(!text.contains('\t'), "{text}");
        assert!(text.contains("  Halter checked this tool."), "{text}");
        assert!(text.lines().all(|line| display_width(line) <= 60), "{text}");
        assert!(!text.contains("\nHalter"), "{text}");
    }

    #[test]
    fn a_table_gives_way_where_a_description_would_get_too_little_room() {
        let page = tools_page(vec![row("create_issue", ToolWord::Ask, "Create.")]);
        let before_description = "create_issue   Word   Tokens   Server says   ".len();
        let table = page.text(before_description + LEAST_DESCRIPTION);
        assert!(table.contains("Server says   Description\n"), "{table}");
        let in_turn = page.text(before_description + LEAST_DESCRIPTION - 1);
        assert!(in_turn.contains("\nDescription   Create.\n"), "{in_turn}");
    }

    #[test]
    fn keys_wrap_beside_themselves() {
        let foot = |width| keys(&[("y", "run it")], width);
        assert!(foot(10).starts_with("y   run it\n"));
        assert!(foot(9).starts_with("y   run\n    it\n"));
        assert_eq!(
            keys(&[("y", "start it now"), ("n", "leave it")], 13),
            "y   start it\n    now\nn   leave it\n\nYour answer: "
        );
    }

    #[test]
    fn sizes_are_short_and_a_word_with_a_space_is_quoted() {
        let sizes = [999, 1_000, 999_949, 1_000_000, 2_500_000_000].map(size_words);
        assert_eq!(
            sizes,
            ["999 bytes", "1.0 KB", "999.9 KB", "1.0 MB", "2.5 GB"]
        );
        let words = ["/opt/serve", "--port=1", "a b", "it's", ""].map(quoted);
        assert_eq!(
            words,
            ["/opt/serve", "--port=1", "'a b'", r"'it'\''s'", "''"]
        );
    }
}
