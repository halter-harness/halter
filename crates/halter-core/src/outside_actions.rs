//! What a session's commands may have changed that no rewind takes back, from its record.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::approval::{Decision, Question};
use crate::boundary::Boundary;
use crate::brew::install_as_a_server_call;
use crate::event::{CalledServer, Entry, Line, SessionChange, ToolStatus};
use crate::extensions::OfferedServer;
use crate::job_ending::JobEnding;
use crate::network_log::HOSTS_KEPT;
use crate::network_use::NetworkUse;
use crate::open_folders::opened_in;
use crate::page_store::PAGES_VARIABLE;
use crate::push::push_tool::push_as_a_server_call;
use crate::receipt::{CallOutcome, OutsideAction, OutsideCall};
use crate::run_outside::{OutsideInput, RUN_OUTSIDE};
use crate::sandbox_setting::SandboxSetting;
use crate::show_tool::SHOW;
use crate::tool_call::{Checked, check};
use crate::tool_findings::never_sent;
use crate::tool_word::ToolWord;

/// What a session did after one of its lines that reaches further than its workspace's files.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct OutsideReach {
    /// How many calls and runs of the user's check there were. A background job that was running at
    /// the line counts as one more.
    pub(crate) calls: u32,
    /// How many of them were commands, the check's runs and the calls that started a job among them.
    /// A helper counts as one more, however many it ran.
    pub(crate) commands: u32,
    /// The commands that reached a host, held a credential, ran after a question or were cut
    /// off, in the record's order.
    pub(crate) actions: Vec<OutsideAction>,
    /// The calls to MCP servers that may have changed something, in the record's order.
    pub(crate) outside_calls: Vec<OutsideCall>,
    /// The folders outside the workspace that the commands could write to, sorted. The project's folder
    /// for pages is one of them only when a call named it, since nothing gets there by chance.
    pub(crate) folders: Vec<String>,
    /// Those of `folders` that are Halter's own: the session's temporary folder, which goes when
    /// the session is closed, and the project's cache.
    pub(crate) own_folders: Vec<String>,
    /// Whether Halter's proxy counted the hosts that every command reached.
    pub(crate) network_known: bool,
}

/// What a call to the tool `name` with `input` did if it is a step that Halter itself takes outside, in
/// the form of a call to a server.
fn own_step_outside(name: &str, input: &serde_json::Value) -> Option<CalledServer> {
    push_as_a_server_call(name, input).or_else(|| install_as_a_server_call(name, input))
}

/// What the session of `lines` did after the line `target`.
///
/// Every line counts, also those on a branch a rewind left: what a command did elsewhere stays
/// done.
pub(crate) fn outside_reach(lines: &[Line], target: u64, workspace: &Path) -> OutsideReach {
    let mut reach = OutsideReach {
        network_known: true,
        ..OutsideReach::default()
    };
    let manifest = lines.first().and_then(|line| match &line.entry {
        Entry::SessionStarted(manifest) => Some(manifest),
        _ => None,
    });
    let session = manifest.map_or("", |manifest| &manifest.session_id);
    let first = manifest.and_then(|manifest| manifest.boundary.as_ref());
    let mut boundary = first;
    let extensions = manifest.and_then(|manifest| manifest.extensions.as_ref());
    let mut words = Words::at_start(extensions.map_or(&[], |extensions| &extensions.servers));
    let mut questions = Questions::default();
    let mut running = Running::new();
    let mut calling: Option<(&str, OutsideCall)> = None;
    let mut last_call = (0, false);
    let mut jobs = RunningJobs::default();
    for line in lines {
        match &line.entry {
            Entry::SessionResumed {
                boundary: own,
                servers: own_servers,
                ..
            } => {
                boundary = own.as_deref().or(first);
                words.start_again(own_servers.as_deref());
            }
            Entry::SessionChanged(change) => words.change(change),
            Entry::ApprovalRequested { .. } | Entry::ApprovalDecided { .. } => {
                questions.read(&line.entry);
            }
            Entry::ToolCallStarted {
                call_id,
                name,
                input,
                server,
                ..
            } => {
                // A later call can have the same id, and its own question.
                let allowed_when_asked = questions.allowed.take() == Some(call_id);
                last_call = (line.seq, allowed_when_asked);
                if line.seq <= target {
                    continue;
                }
                reach.calls += 1;
                add_pages(&mut reach, boundary, session, (name, input));
                if let Some((command, grants, boundary)) = command_of(name, input, boundary) {
                    add_command(&mut reach, boundary, workspace, session);
                    let action = started(line.seq, command, grants, allowed_when_asked);
                    begin(&mut reach, &mut running, RunBy::Call(call_id), action);
                }
                if let Some(server) = server
                    && words.on(name) != Some(ToolWord::Read)
                {
                    calling = Some((call_id, sent(line.seq, server, allowed_when_asked)));
                }
                if let Some(own) = own_step_outside(name, input) {
                    calling = Some((call_id, sent(line.seq, &own, allowed_when_asked)));
                }
            }
            Entry::ToolCallFinished {
                call_id,
                status,
                duration_ms,
                network,
                ..
            } => {
                // A call that was allowed can still end before it starts.
                questions.allowed = None;
                let ended = calling.take_if(|(id, _)| id == call_id);
                let named = ended.and_then(|(_, call)| answered(call, *status, *duration_ms));
                reach.outside_calls.extend(named);
                let (by, used) = (RunBy::Call(call_id), network.as_deref());
                end(&mut reach, &mut running, by, *status, used);
            }
            Entry::JobStarted { .. } | Entry::JobEnded { .. } => {
                let ended = jobs.read(line, last_call, boundary);
                if let Some(job) = ended.filter(|_| line.seq > target) {
                    add_job(&mut reach, job, target, workspace, session);
                }
            }
            entry if line.seq > target => {
                let place = (boundary, workspace, session);
                read_check_or_helper(&mut reach, &mut running, line.seq, entry, place);
            }
            _ => {}
        }
    }
    for job in jobs.0.into_values() {
        add_job(&mut reach, job, target, workspace, session);
    }
    add_opened(&mut reach, lines, target);
    let still_open = running.into_iter().map(|(_, action)| action);
    reach.actions.extend(still_open);
    // A job that ended is named with the call that started it.
    reach.actions.sort_by_key(|action| action.call_seq);
    reach.outside_calls.extend(calling.map(|(_, call)| call));
    reach.folders.sort();
    reach
}

/// The command that a call to the tool `name` with `input` runs, its credentials and the boundary that
/// holds it, or none when it runs none. The `boundary` holds the commands of the shell.
fn command_of<'a>(
    name: &str,
    input: &Value,
    boundary: Option<&'a Boundary>,
) -> Option<(String, Vec<String>, Option<&'a Boundary>)> {
    if name == RUN_OUTSIDE {
        let asked = OutsideInput::read(input).ok()?;
        return Some((asked.command, Vec::new(), None));
    }
    match check(name, input) {
        Checked::Shell {
            command, grants, ..
        } => Some((command, grants.names, boundary)),
        _ => None,
    }
}

/// A background job that has started, with nothing known yet of how it ended.
struct RunningJob<'a> {
    action: OutsideAction,
    /// The boundary it started under.
    boundary: Option<&'a Boundary>,
}

/// The questions about whole calls, each with its call's id.
#[derive(Default)]
struct Questions<'a> {
    /// The last one asked.
    asked: Option<&'a String>,
    /// The one that was allowed, until its call has begun.
    allowed: Option<&'a String>,
}

impl<'a> Questions<'a> {
    fn read(&mut self, entry: &'a Entry) {
        match entry {
            Entry::ApprovalRequested {
                call_id, question, ..
            } => {
                self.asked = match question {
                    Question::Command { .. } | Question::ToolCall { .. } => Some(call_id),
                    Question::Keys { .. } | Question::Hosts { .. } | Question::Folder { .. } => {
                        None
                    }
                };
            }
            Entry::ApprovalDecided {
                call_id, decision, ..
            } if self.asked == Some(call_id) => {
                self.allowed = (*decision == Decision::Allowed).then_some(call_id);
            }
            _ => {}
        }
    }
}

/// The jobs that have started and not ended, each by its number.
#[derive(Default)]
struct RunningJobs<'a>(BTreeMap<u32, RunningJob<'a>>);

impl<'a> RunningJobs<'a> {
    /// Reads the `line` about a job, and returns the job when the line says how it ended. The
    /// `last_call` is where the last call began and whether its question was allowed: the line of
    /// a start comes while the call that starts the job runs.
    fn read(
        &mut self,
        line: &Line,
        last_call: (u64, bool),
        boundary: Option<&'a Boundary>,
    ) -> Option<RunningJob<'a>> {
        match &line.entry {
            Entry::JobStarted { job, command, .. } => {
                let (call_seq, allowed_when_asked) = last_call;
                let action = OutsideAction {
                    job: Some(*job),
                    ..started(call_seq, command.clone(), Vec::new(), allowed_when_asked)
                };
                self.0.insert(*job, RunningJob { action, boundary });
                None
            }
            Entry::JobEnded {
                job,
                ending,
                network,
                ..
            } => {
                let mut job = self.0.remove(job)?;
                job.action = with_network(job.action, network.as_deref());
                job.action.cut_off = *ending == JobEnding::CutOff;
                let started = !matches!(ending, JobEnding::FailedToStart { .. });
                started.then_some(job)
            }
            _ => None,
        }
    }
}

/// Adds what a job did that ran at some moment after the line `target`.
fn add_job(
    reach: &mut OutsideReach,
    job: RunningJob<'_>,
    target: u64,
    workspace: &Path,
    session: &str,
) {
    // The call that started a later one is counted already.
    reach.calls += u32::from(job.action.call_seq <= target);
    reach.commands += 1;
    add_reach(reach, job.boundary, workspace, session);
    reach.actions.extend(worth_naming(job.action));
}

/// Reads the line `entry` with the number `seq` when it is one of a run of the user's check or of a
/// helper. `place` is the boundary, the workspace and the session's id.
fn read_check_or_helper(
    reach: &mut OutsideReach,
    running: &mut Running<'_>,
    seq: u64,
    entry: &Entry,
    (boundary, workspace, session): (Option<&Boundary>, &Path, &str),
) {
    match entry {
        Entry::CheckStarted { command, .. } => {
            reach.calls += 1;
            add_command(reach, boundary, workspace, session);
            let action = started(seq, command.clone(), Vec::new(), false);
            begin(reach, running, RunBy::Check, action);
        }
        Entry::CheckFinished {
            status, network, ..
        } => end(reach, running, RunBy::Check, *status, network.as_deref()),
        Entry::HelperStarted { helper, role, .. } if role.runs_commands() => {
            // How many commands it ran is not known here, so it counts as one.
            add_command(reach, boundary, workspace, session);
            // Its commands stand in its own record, so it is named in their place.
            let action = started(seq, format!("helper {helper}"), Vec::new(), false);
            begin(reach, running, RunBy::Helper(*helper), action);
        }
        Entry::HelperEnded {
            helper,
            outcome,
            network,
            ..
        } => end(
            reach,
            running,
            RunBy::Helper(*helper),
            outcome.status(),
            network.as_deref(),
        ),
        _ => {}
    }
}

/// What runs commands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RunBy<'a> {
    /// The call with this id.
    Call(&'a str),
    /// The user's check.
    Check,
    /// The helper with this number.
    Helper(u32),
}

/// What runs commands now, and what is known of each.
type Running<'a> = Vec<(RunBy<'a>, OutsideAction)>;

/// Adds `action` to what runs. Only helpers run side by side, so anything else that is still open
/// was a run of the check that Halter died with.
fn begin<'a>(
    reach: &mut OutsideReach,
    running: &mut Running<'a>,
    by: RunBy<'a>,
    action: OutsideAction,
) {
    let is_helper = |by: RunBy<'_>| matches!(by, RunBy::Helper(_));
    let cut_off = running.extract_if(.., |(other, _)| !(is_helper(by) && is_helper(*other)));
    reach.actions.extend(cut_off.map(|(_, action)| action));
    running.push((by, action));
}

/// Takes in the end of what `by` ran, if that is still open.
fn end(
    reach: &mut OutsideReach,
    running: &mut Running<'_>,
    by: RunBy<'_>,
    status: ToolStatus,
    network: Option<&NetworkUse>,
) {
    if let Some(at) = running.iter().position(|(other, _)| *other == by) {
        let (_, action) = running.remove(at);
        let action = finished(action, status, network);
        reach.actions.extend(worth_naming(action));
    }
}

/// A command that the line `call_seq` started, with nothing known yet of how it ended.
fn started(
    call_seq: u64,
    command: String,
    credentials: Vec<String>,
    allowed_when_asked: bool,
) -> OutsideAction {
    OutsideAction {
        call_seq,
        command,
        job: None,
        hosts: Vec::new(),
        requests_unnamed: 0,
        credentials,
        allowed_when_asked,
        cut_off: true,
    }
}

/// A call to `server` that the line `call_seq` started, with nothing known yet of its answer.
fn sent(call_seq: u64, server: &CalledServer, allowed_when_asked: bool) -> OutsideCall {
    OutsideCall {
        call_seq,
        server: server.clone(),
        allowed_when_asked,
        outcome: CallOutcome::NoAnswer,
    }
}

/// `call` with how it came out, or none when it was never sent.
fn answered(
    call: OutsideCall,
    status: ToolStatus,
    duration_ms: Option<u64>,
) -> Option<OutsideCall> {
    let outcome = outcome(status, duration_ms)?;
    Some(OutsideCall { outcome, ..call })
}

/// `action` with what the line that ends its call says.
fn finished(
    mut action: OutsideAction,
    status: ToolStatus,
    network: Option<&NetworkUse>,
) -> OutsideAction {
    action.cut_off = status == ToolStatus::Unknown;
    with_network(action, network)
}

/// `action` with the hosts that `network` says it reached.
fn with_network(mut action: OutsideAction, network: Option<&NetworkUse>) -> OutsideAction {
    if let Some(network) = network {
        action.hosts.clone_from(&network.reached);
        // Requests that were refused are among those left out. With room for more hosts, every
        // one of them was.
        if network.reached.len() >= HOSTS_KEPT {
            action.requests_unnamed = network.left_out;
        }
    }
    action
}

/// The user's words on the tools of the session's MCP servers.
struct Words<'a> {
    /// The words in the process that is running.
    now: BTreeMap<&'a str, ToolWord>,
    /// The servers whose tools the model is offered.
    offered: Vec<&'a OfferedServer>,
}

impl<'a> Words<'a> {
    /// The words of the process that started the session with `servers`.
    fn at_start(servers: &'a [OfferedServer]) -> Words<'a> {
        let mut words = Words {
            now: BTreeMap::new(),
            offered: servers.iter().collect(),
        };
        words.start_again(None);
        words
    }

    /// Goes by the words of a process that opened the session again and can use `servers`, or all
    /// that the model is offered.
    fn start_again(&mut self, servers: Option<&'a [OfferedServer]>) {
        let servers = servers.map_or_else(|| self.offered.clone(), |own| own.iter().collect());
        let tools = servers.into_iter().flat_map(|server| &server.tools);
        self.now = tools.map(|tool| (tool.name.as_str(), tool.word)).collect();
    }

    /// Takes in what the user changed since.
    fn change(&mut self, change: &'a SessionChange) {
        let more = change.more_tools.iter().flat_map(|more| &more.servers);
        self.offered.extend(more);
        let given = change
            .tools
            .iter()
            .map(|(name, word)| (name.as_str(), *word));
        self.now.extend(given);
    }

    /// The word on the tool the model calls by `name`.
    fn on(&self, name: &str) -> Option<ToolWord> {
        self.now.get(name).copied()
    }
}

/// What came of a call that ended with `status`, or none when it was never sent.
fn outcome(status: ToolStatus, duration_ms: Option<u64>) -> Option<CallOutcome> {
    if never_sent(status, duration_ms) {
        return None;
    }
    match status {
        ToolStatus::Completed => Some(CallOutcome::Done),
        ToolStatus::Failed => Some(CallOutcome::Failed),
        ToolStatus::Unknown => Some(CallOutcome::NoAnswer),
        ToolStatus::TimedOut
        | ToolStatus::Cancelled
        | ToolStatus::NotRun
        | ToolStatus::Rejected
        | ToolStatus::RefusedByBoundary => None,
    }
}

/// A session with no boundary in its record had no sandbox.
fn goes_through_the_proxy(boundary: Option<&Boundary>) -> bool {
    boundary.is_some_and(|boundary| match boundary.sandbox {
        SandboxSetting::Os => true,
        SandboxSetting::Outside => false,
    })
}

/// Counts one more command of the session with the id `session`, and adds what it could reach.
fn add_command(
    reach: &mut OutsideReach,
    boundary: Option<&Boundary>,
    workspace: &Path,
    session: &str,
) {
    reach.commands += 1;
    add_reach(reach, boundary, workspace, session);
}

/// Adds the project's folder for pages when the call `name` with this `input` names it.
fn add_pages(
    reach: &mut OutsideReach,
    boundary: Option<&Boundary>,
    session: &str,
    (name, input): (&str, &serde_json::Value),
) {
    let pages = boundary.and_then(|boundary| boundary.pages_folder(session));
    let Some(pages) = pages.filter(|pages| !reach.folders.contains(pages)) else {
        return;
    };
    let input = input.to_string();
    if name == SHOW || input.contains(PAGES_VARIABLE) || input.contains(pages.as_str()) {
        reach.folders.push(pages.clone());
    }
}

/// Adds the folders outside the workspace that commands of the session with the id `session`
/// could write to, and whether Halter's proxy counted the hosts they reached.
fn add_reach(
    reach: &mut OutsideReach,
    boundary: Option<&Boundary>,
    workspace: &Path,
    session: &str,
) {
    reach.network_known &= goes_through_the_proxy(boundary);
    let writable = boundary.map_or(&[][..], |boundary| &boundary.writable);
    let halter_home = boundary.and_then(|boundary| boundary.halter_home(session));
    let pages = boundary.and_then(|boundary| boundary.pages_folder(session));
    for folder in writable {
        let path = Path::new(folder);
        let is_known = path.starts_with(workspace) || reach.folders.contains(folder);
        if is_known || pages == Some(folder) {
            continue;
        }
        reach.folders.push(folder.clone());
        if halter_home.is_some_and(|home| path.starts_with(home)) {
            reach.own_folders.push(folder.clone());
        }
    }
}

/// Adds the folders that the user opened in the session of `lines` and that a command could write to
/// after the line `target`. What runs already when they open one never writes there.
fn add_opened(reach: &mut OutsideReach, lines: &[Line], target: u64) {
    let runs_a_command = |line: &Line| match &line.entry {
        Entry::ToolCallStarted { name, input, .. } => {
            matches!(check(name, input), Checked::Shell { .. })
        }
        Entry::JobStarted { .. } | Entry::CheckStarted { .. } => true,
        _ => false,
    };
    let last = lines.iter().rfind(|line| runs_a_command(line));
    let Some(last) = last.map(|line| line.seq).filter(|last| *last > target) else {
        return;
    };
    for opened in opened_in(lines, |_| true) {
        if opened.first_yes < last && !reach.folders.contains(&opened.folder) {
            reach.folders.push(opened.folder);
        }
    }
}

/// The action, unless nothing says that it reached further than the workspace.
fn worth_naming(action: OutsideAction) -> Option<OutsideAction> {
    let says_nothing = action.hosts.is_empty()
        && action.requests_unnamed == 0
        && action.credentials.is_empty()
        && !action.allowed_when_asked
        && !action.cut_off;
    (!says_nothing).then_some(action)
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use serde_json::json;

    use super::*;
    use crate::event::CalledServer;

    /// Line 0 of a session in the sandbox, whose workspace is `/work/project`.
    fn first_line() -> Value {
        let record = include_str!("../tests/fixtures/boundary_record.jsonl");
        let line = record.lines().next().unwrap();
        let mut line: Value = serde_json::from_str(line).unwrap();
        line["session_id"] = json!("s1");
        line["boundary"]["writable"] = json!([
            "/work/project",
            "/work/project/sub",
            "/home/someone/.halter/temp/s1",
            "/home/someone/.halter/cache/project",
            "/var/cache",
        ]);
        line
    }

    fn record(entries: Vec<Value>) -> Vec<Line> {
        let first: Line = serde_json::from_value(first_line()).unwrap();
        let entries = entries.into_iter().flat_map(|entry| match entry {
            Value::Array(entries) => entries,
            entry => vec![entry],
        });
        let rest = entries.zip(1..).map(|(entry, seq)| Line {
            seq,
            parent: Some(seq - 1),
            ts: Timestamp::UNIX_EPOCH,
            entry: serde_json::from_value(entry).unwrap(),
        });
        std::iter::once(first).chain(rest).collect()
    }

    fn started(id: &str, input: &Value) -> Value {
        json!({"type": "tool_call_started", "call_id": id, "name": "shell", "input": input,
            "before_sha256": null, "after_sha256": null})
    }

    fn finished(id: &str, status: &str, reached: &[&str]) -> Value {
        json!({"type": "tool_call_finished", "call_id": id, "status": status, "output": "",
            "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0,
            "network": {"reached": reached, "refused": []}})
    }

    fn ran(id: &str, command: &str, reached: &[&str]) -> Value {
        let input = json!({"command": command});
        json!([started(id, &input), finished(id, "completed", reached)])
    }

    fn decided(id: &str, question: &Value, decision: &str) -> Value {
        json!([
            {"type": "approval_requested", "call_id": id, "input_sha256": "00",
                "question": question},
            {"type": "approval_decided", "call_id": id, "decision": decision,
                "decided_by": "person", "waited_ms": 1},
        ])
    }

    fn command_question() -> Value {
        let finding = json!({"finding": "ask_rule", "words": ["npm"], "from": "policy.toml"});
        json!({"kind": "command", "findings": [finding], "script_files": []})
    }

    fn resumed(boundary: Option<&Value>) -> Value {
        let mut line = json!({"type": "session_resumed", "bytes_cut": 0, "calls_in_doubt": [],
            "halter": {"version": "0.0.1", "commit": "2", "dirty": false},
            "limits": {"max_turns": 1, "max_seconds": 1, "max_cost_usd": null}});
        if let Some(boundary) = boundary {
            line["boundary"] = boundary.clone();
        }
        line
    }

    fn reach(entries: Vec<Value>) -> OutsideReach {
        outside_reach(&record(entries), 0, Path::new("/work/project"))
    }

    fn action(call_seq: u64, command: &str) -> OutsideAction {
        OutsideAction {
            call_seq,
            command: command.to_owned(),
            job: None,
            hosts: Vec::new(),
            requests_unnamed: 0,
            credentials: Vec::new(),
            allowed_when_asked: false,
            cut_off: false,
        }
    }

    #[test]
    fn a_command_is_named_for_each_thing_that_reaches_outside_the_workspace() {
        let deploy = json!({"command": "./deploy", "grants": ["DEPLOY_TOKEN"]});
        let reach = reach(vec![
            ran("c1", "ls", &[]),
            ran("c2", "pip install x", &["pypi.org"]),
            started("c3", &deploy),
            finished("c3", "completed", &[]),
            decided("c4", &command_question(), "allowed"),
            ran("c4", "npm publish", &[]),
            started("c5", &json!({"command": "make"})),
            finished("c5", "unknown", &[]),
        ]);
        let expected = [
            OutsideAction {
                hosts: vec!["pypi.org".to_owned()],
                ..action(3, "pip install x")
            },
            OutsideAction {
                credentials: vec!["DEPLOY_TOKEN".to_owned()],
                ..action(5, "./deploy")
            },
            OutsideAction {
                allowed_when_asked: true,
                ..action(9, "npm publish")
            },
            OutsideAction {
                cut_off: true,
                ..action(11, "make")
            },
        ];
        assert_eq!(reach.actions, expected);
        assert_eq!((reach.calls, reach.commands), (5, 5));
        assert!(reach.network_known);
        let own = [
            "/home/someone/.halter/temp/s1",
            "/home/someone/.halter/cache/project",
        ];
        assert_eq!(reach.own_folders, own);
        assert_eq!(reach.folders, [own[1], own[0], "/var/cache"]);
    }

    #[test]
    fn the_folder_for_pages_counts_once_a_call_names_it() {
        let pages = "/home/someone/.halter/pages/project/files";
        let folders = |name: &str, input: Value| {
            let mut call = started("c1", &input);
            call["name"] = json!(name);
            let mut lines = record(vec![call, finished("c1", "completed", &[])]);
            let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
                panic!("line 0 starts the session");
            };
            let boundary = manifest.boundary.as_mut().unwrap();
            boundary.writable.push(pages.to_owned());
            let reach = outside_reach(&lines, 0, Path::new("/work/project"));
            assert!(!reach.own_folders.contains(&pages.to_owned()));
            reach.folders.contains(&pages.to_owned())
        };
        let edit = |path: String| json!({"path": path, "old_text": "", "new_text": "a"});
        assert!(folders("show", json!({"path": "report.md"})));
        assert!(folders(
            "shell",
            json!({"command": "ls > \"$HALTER_PAGES/a.md\""})
        ));
        assert!(folders("edit", edit(format!("{pages}/a.md"))));
        assert!(!folders("shell", json!({"command": "ls"})));
        assert!(!folders("edit", edit("a.md".to_owned())));
    }

    #[test]
    fn a_command_outside_the_sandbox_is_named_and_leaves_its_hosts_unknown() {
        let question = json!({"kind": "tool_call", "name": "run_outside",
            "findings": [{"finding": "runs_outside"}]});
        let mut outside = ran("c2", "./deploy.sh", &[]);
        outside[0]["name"] = json!("run_outside");
        let reach = reach(vec![
            ran("c1", "./deploy.sh", &[]),
            decided("c2", &question, "allowed"),
            outside,
        ]);
        let expected = OutsideAction {
            allowed_when_asked: true,
            ..action(5, "./deploy.sh")
        };
        assert_eq!(reach.actions, [expected]);
        assert_eq!((reach.calls, reach.commands), (2, 2));
        assert!(!reach.network_known);
    }

    /// A line 0 or a resume's servers: GitHub's tools with the user's word on each.
    fn github(words: &[(&str, &str)]) -> Value {
        let tools: Vec<Value> = words
            .iter()
            .map(|(tool, word)| json!({"name": format!("github__{tool}"), "tool": tool, "word": word}))
            .collect();
        json!([{"name": "github", "pin_sha256": "00", "tools": tools}])
    }

    fn called(id: &str, tool: &str, status: &str) -> Value {
        let mut started = started(id, &json!({"number": 413}));
        started["name"] = json!(format!("github__{tool}"));
        started["server"] = json!({"name": "github", "tool": tool});
        json!([started, finished(id, status, &[])])
    }

    fn outside_call(call_seq: u64, tool: &str, outcome: CallOutcome) -> OutsideCall {
        let (name, tool) = ("github".to_owned(), tool.to_owned());
        OutsideCall {
            call_seq,
            server: CalledServer {
                name,
                tool,
                host: None,
            },
            allowed_when_asked: false,
            outcome,
        }
    }

    #[test]
    fn a_call_to_a_server_is_named_unless_it_only_reads_or_was_never_sent() {
        let words = [
            ("get_issue", "read"),
            ("create_issue", "ask"),
            ("add_comment", "free"),
        ];
        let question = json!({"kind": "tool_call", "name": "github__create_issue",
            "findings": [{"finding": "tool_asks"}]});
        let mut last = called("c6", "add_comment", "completed");
        last.as_array_mut().unwrap().pop();
        let mut not_sent = called("c7", "add_comment", "failed");
        not_sent[1]["duration_ms"] = Value::Null;
        let mut lines = record(vec![
            called("c1", "get_issue", "completed"),
            decided("c2", &question, "allowed"),
            called("c2", "create_issue", "completed"),
            called("c3", "add_comment", "failed"),
            called("c4", "add_comment", "unknown"),
            called("c5", "add_comment", "cancelled"),
            not_sent,
            last,
        ]);
        let mut first = first_line();
        first["extensions"] = json!({"servers": github(&words)});
        lines[0] = serde_json::from_value(first).unwrap();

        let reach = outside_reach(&lines, 0, Path::new("/work/project"));

        let allowed = OutsideCall {
            allowed_when_asked: true,
            ..outside_call(5, "create_issue", CallOutcome::Done)
        };
        assert_eq!(
            reach.outside_calls,
            [
                allowed,
                outside_call(7, "add_comment", CallOutcome::Failed),
                outside_call(9, "add_comment", CallOutcome::NoAnswer),
                outside_call(15, "add_comment", CallOutcome::NoAnswer),
            ]
        );
        assert_eq!((reach.calls, reach.commands), (7, 0));
        assert_eq!(reach.actions, []);
    }

    #[test]
    fn a_call_counts_with_the_word_that_held_when_it_was_made() {
        let given =
            |word: &str| json!({"type": "session_changed", "tools": {"github__get_issue": word}});
        let mut stricter = resumed(None);
        stricter["servers"] = github(&[("get_issue", "ask")]);
        let mut lines = record(vec![
            called("c1", "get_issue", "completed"),
            stricter,
            called("c2", "get_issue", "completed"),
            resumed(None),
            called("c3", "get_issue", "completed"),
            given("free"),
            called("c4", "get_issue", "completed"),
            given("read"),
            called("c5", "get_issue", "completed"),
            given("ask"),
            resumed(None),
            called("c6", "get_issue", "completed"),
        ]);
        let mut first = first_line();
        first["extensions"] = json!({"servers": github(&[("get_issue", "read")])});
        lines[0] = serde_json::from_value(first).unwrap();

        let reach = outside_reach(&lines, 0, Path::new("/work/project"));

        assert_eq!(
            reach.outside_calls,
            [
                outside_call(4, "get_issue", CallOutcome::Done),
                outside_call(10, "get_issue", CallOutcome::Done),
            ]
        );
    }

    #[test]
    fn a_server_added_later_counts_with_its_words_in_every_process_that_has_it() {
        let more = json!({"specs": [], "servers": github(&[("get_issue", "read")])});
        let mut without_it = resumed(None);
        without_it["servers"] = json!([]);
        let lines = record(vec![
            json!({"type": "session_changed", "more_tools": more}),
            resumed(None),
            called("c1", "get_issue", "completed"),
            without_it,
            called("c2", "get_issue", "completed"),
            resumed(None),
            called("c3", "get_issue", "completed"),
        ]);

        let reach = outside_reach(&lines, 0, Path::new("/work/project"));

        // A tool that only reads changes nothing elsewhere.
        let calls = reach.outside_calls;
        assert_eq!(calls, [outside_call(6, "get_issue", CallOutcome::Done)]);
    }

    #[test]
    fn only_an_allowed_question_about_the_command_itself_names_it() {
        let hosts = json!({"kind": "hosts", "hosts": ["a.example"]});
        let reach = reach(vec![
            decided("c1", &command_question(), "refused"),
            ran("c1", "ls", &[]),
            decided("c1", &hosts, "allowed"),
            ran("c1", "ls", &[]),
        ]);
        assert_eq!(reach.actions, []);
    }

    #[test]
    fn an_answer_is_not_carried_over_to_a_later_call_with_the_same_id() {
        let lines = record(vec![
            decided("c1", &command_question(), "allowed"),
            ran("c1", "npm publish", &[]),
            decided("c2", &command_question(), "allowed"),
            finished("c2", "cancelled", &[]),
            ran("c1", "ls", &[]),
            ran("c2", "ls", &[]),
        ]);
        let reach = outside_reach(&lines, 4, Path::new("/work/project"));
        assert_eq!((reach.commands, reach.actions), (2, Vec::new()));
        let lines = record(vec![
            decided("c1", &command_question(), "allowed"),
            started("c1", &json!({"command": "npm publish"})),
            ran("c1", "ls", &[]),
        ]);
        let reach = outside_reach(&lines, 3, Path::new("/work/project"));
        assert_eq!((reach.commands, reach.actions), (1, Vec::new()));
    }

    #[test]
    fn requests_are_counted_only_when_a_host_with_no_name_can_be_among_them() {
        let hosts: Vec<String> = (0..HOSTS_KEPT).map(|at| format!("h{at}.example")).collect();
        let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
        let crawl = |reached: &[&str]| {
            let mut end = finished("c1", "completed", reached);
            end["network"]["left_out"] = json!(15);
            reach(vec![started("c1", &json!({"command": "crawl"})), end]).actions
        };
        let crawled = OutsideAction {
            hosts: hosts.iter().map(|&host| host.to_owned()).collect(),
            requests_unnamed: 15,
            ..action(1, "crawl")
        };
        assert_eq!(crawl(&hosts), [crawled]);
        assert_eq!(crawl(&hosts[1..])[0].requests_unnamed, 0);
        assert_eq!(crawl(&[]), []);
    }

    fn job_started(job: u32, id: &str, command: &str) -> Value {
        json!({"type": "job_started", "job": job, "call_id": id, "command": command, "ports": [],
            "output_file": format!("outputs/job-{job}.txt")})
    }

    fn job_ended(job: u32, ending: &str, reached: &[&str]) -> Value {
        json!({"type": "job_ended", "job": job, "ending": ending, "reason": "no shell",
            "ran_ms": 1, "output_bytes": 0, "network": {"reached": reached, "refused": []}})
    }

    /// A call that starts a job, with the line about the job.
    fn starts(job: u32, id: &str, command: &str) -> Value {
        let mut call = started(id, &json!({"action": "start", "command": command}));
        call["name"] = json!("job");
        json!([
            call,
            job_started(job, id, command),
            finished(id, "completed", &[])
        ])
    }

    fn by_job(job: u32, call_seq: u64, command: &str) -> OutsideAction {
        OutsideAction {
            job: Some(job),
            ..action(call_seq, command)
        }
    }

    #[test]
    fn a_job_is_named_like_a_command_with_the_call_that_started_it() {
        let reach = reach(vec![
            starts(1, "c1", "npm run dev"),
            starts(2, "c2", "make test"),
            decided("c3", &command_question(), "allowed"),
            starts(3, "c3", "npm publish"),
            starts(4, "c4", "make watch"),
            starts(5, "c5", "make docs"),
            ran("c6", "pip install x", &["pypi.org"]),
            job_ended(3, "stopped_by_model", &[]),
            job_ended(1, "stopped_by_user", &["a.example"]),
            job_ended(2, "stopped_by_model", &[]),
            job_ended(4, "cut_off", &[]),
            job_ended(5, "rewound", &[]),
        ]);
        let hosts = |host: &str| vec![host.to_owned()];
        let expected = [
            OutsideAction {
                hosts: hosts("a.example"),
                ..by_job(1, 1, "npm run dev")
            },
            OutsideAction {
                allowed_when_asked: true,
                ..by_job(3, 9, "npm publish")
            },
            OutsideAction {
                cut_off: true,
                ..by_job(4, 12, "make watch")
            },
            OutsideAction {
                hosts: hosts("pypi.org"),
                ..action(18, "pip install x")
            },
        ];
        assert_eq!(reach.actions, expected);
        assert_eq!((reach.calls, reach.commands), (6, 6));
        assert_eq!(reach.folders.last().unwrap(), "/var/cache");
    }

    #[test]
    fn a_job_counts_when_it_ran_after_the_line_though_it_started_before() {
        let lines = record(vec![
            starts(1, "c1", "npm run dev"),
            starts(2, "c2", "make"),
            job_ended(2, "stopped_by_model", &["b.example"]),
            job_ended(1, "stopped_by_user", &["a.example"]),
        ]);
        let after = |target| outside_reach(&lines, target, Path::new("/work/project"));
        let dev = OutsideAction {
            hosts: vec!["a.example".to_owned()],
            ..by_job(1, 1, "npm run dev")
        };
        let reach = after(7);
        assert_eq!(reach.actions, [dev]);
        assert_eq!((reach.calls, reach.commands), (1, 1));
        assert_eq!(reach.folders.last().unwrap(), "/var/cache");
        assert_eq!((after(8).calls, after(8).commands), (0, 0));
    }

    #[test]
    fn a_job_that_never_started_did_nothing() {
        let reach = reach(vec![
            starts(1, "c1", "npm run dev"),
            job_ended(1, "failed_to_start", &["a.example"]),
        ]);
        assert_eq!((reach.calls, reach.commands), (1, 0));
        assert_eq!(reach.actions, []);
    }

    #[test]
    fn a_job_that_still_runs_counts_with_the_boundary_it_started_under() {
        let mut other = first_line()["boundary"].clone();
        other["sandbox"] = json!("outside");
        let reach = reach(vec![starts(1, "c1", "npm run dev"), resumed(Some(&other))]);
        assert_eq!((reach.calls, reach.commands), (1, 1));
        let running = OutsideAction {
            cut_off: true,
            ..by_job(1, 1, "npm run dev")
        };
        assert_eq!(reach.actions, [running]);
        assert!(reach.network_known);
        assert_eq!(reach.folders.last().unwrap(), "/var/cache");

        let lines = record(vec![resumed(Some(&other)), starts(1, "c1", "npm run dev")]);
        let unwatched = outside_reach(&lines, 1, Path::new("/work/project"));
        assert!(!unwatched.network_known);
    }

    #[test]
    fn a_command_with_no_end_in_the_record_counts_as_cut_off() {
        let reach = reach(vec![started("c1", &json!({"command": "make"}))]);
        let cut_off = OutsideAction {
            cut_off: true,
            ..action(1, "make")
        };
        assert_eq!(reach.actions, [cut_off]);
    }

    fn check_started() -> Value {
        json!({"type": "check_started", "command": "make test"})
    }

    fn check_finished(status: &str, reached: &[&str]) -> Value {
        json!({"type": "check_finished", "status": status, "output": "", "exit_code": 0,
            "duration_ms": 1, "bytes_left_out": 0,
            "network": {"reached": reached, "refused": []}})
    }

    #[test]
    fn a_run_of_the_users_check_counts_as_a_command() {
        let reach = reach(vec![
            check_started(),
            check_finished("completed", &["pypi.org"]),
            check_started(),
            check_finished("completed", &[]),
        ]);
        let reached = OutsideAction {
            hosts: vec!["pypi.org".to_owned()],
            ..action(1, "make test")
        };
        assert_eq!(reach.actions, [reached]);
        assert_eq!((reach.calls, reach.commands), (2, 2));
        assert_eq!(reach.folders.len(), 3);
        assert!(reach.network_known);
    }

    #[test]
    fn a_check_with_no_end_is_cut_off_also_when_more_ran_after_it() {
        let cut_off = |seq| OutsideAction {
            cut_off: true,
            ..action(seq, "make test")
        };
        let again = reach(vec![
            check_started(),
            check_started(),
            check_finished("completed", &[]),
        ]);
        assert_eq!(again.actions, [cut_off(1)]);
        let then_a_command = reach(vec![check_started(), ran("c1", "ls", &[])]);
        assert_eq!(then_a_command.actions, [cut_off(1)]);
        let at_the_end = reach(vec![ran("c1", "ls", &[]), check_started()]);
        assert_eq!(at_the_end.actions, [cut_off(3)]);
    }

    #[test]
    fn a_check_without_a_sandbox_leaves_the_hosts_unknown_and_an_earlier_one_is_left_out() {
        let outside = first_line()["boundary"].clone();
        let mut outside = outside;
        outside["sandbox"] = json!("outside");
        let entries = vec![resumed(Some(&outside)), check_started()];
        let lines = record(entries);
        let workspace = Path::new("/work/project");
        assert!(!outside_reach(&lines, 0, workspace).network_known);
        assert_eq!(outside_reach(&lines, 2, workspace).calls, 0);
    }

    #[test]
    fn a_helper_counts_as_one_action_with_every_host_it_reached() {
        let starts = |helper: u32| {
            json!({"type": "helper_started", "helper": helper, "role": "explorer",
                "model": "m", "record": format!("helpers/{helper}/record.jsonl")})
        };
        let ends = |helper: u32, end: &str, reached: &[&str]| {
            json!({"type": "helper_ended", "helper": helper, "outcome": end,
                "reason": "completed", "network": {"reached": reached, "refused": []},
                "used": {"turns": 1, "usage": {"input_tokens": 1, "cache_read_tokens": 0,
                    "cache_write_tokens": 0, "output_tokens": 1}, "cost_usd": null}})
        };
        // Those that run side by side end in any order.
        let overlapping = reach(vec![
            starts(1),
            starts(2),
            starts(3),
            ends(3, "ended", &["pypi.org"]),
            ends(1, "ended", &["example.com"]),
        ]);
        let reached = |seq: u64, host: &str| OutsideAction {
            hosts: vec![host.to_owned()],
            ..action(seq, &format!("helper {seq}"))
        };
        let never_ended = OutsideAction {
            cut_off: true,
            ..action(2, "helper 2")
        };
        assert_eq!(
            overlapping.actions,
            [
                reached(1, "example.com"),
                never_ended,
                reached(3, "pypi.org")
            ]
        );

        let lines = vec![
            starts(1),
            ends(1, "ended", &["pypi.org"]),
            starts(2),
            ends(2, "ended", &[]),
            starts(3),
            ends(3, "cut_off", &["example.com"]),
        ];
        let reach = reach(lines);
        let first = OutsideAction {
            hosts: vec!["pypi.org".to_owned()],
            ..action(1, "helper 1")
        };
        let cut_off = OutsideAction {
            hosts: vec!["example.com".to_owned()],
            cut_off: true,
            ..action(5, "helper 3")
        };
        assert_eq!(reach.actions, [first, cut_off]);
        assert_eq!((reach.calls, reach.commands), (0, 3));
        assert_eq!(reach.folders.len(), 3);
        assert!(reach.network_known);

        // An advisor runs no command, whether its question had an answer or not.
        let mut asks = starts(1);
        asks["role"] = json!("advisor");
        let asked =
            super::outside_reach(&record(vec![asks.clone()]), 0, Path::new("/work/project"));
        assert_eq!((asked.commands, asked.actions), (0, Vec::new()));
        assert!(asked.network_known);

        let lines = record(vec![starts(1)]);
        let workspace = Path::new("/work/project");
        assert!(outside_reach(&lines, 0, workspace).actions[0].cut_off);
        assert_eq!(outside_reach(&lines, 1, workspace).actions, []);
        let mut outside = first_line()["boundary"].clone();
        outside["sandbox"] = json!("outside");
        let lines = record(vec![resumed(Some(&outside)), starts(1)]);
        assert!(!outside_reach(&lines, 1, workspace).network_known);
    }

    #[test]
    fn what_ran_before_the_line_is_left_out() {
        let lines = record(vec![ran("c1", "pip install x", &["pypi.org"])]);
        let reach = outside_reach(&lines, 2, Path::new("/work/project"));
        let nothing = OutsideReach {
            network_known: true,
            ..OutsideReach::default()
        };
        assert_eq!(reach, nothing);
    }

    #[test]
    fn an_edit_is_a_call_and_no_command() {
        let mut edit = started("c1", &json!({"path": "a", "old_text": "", "new_text": "b"}));
        edit["name"] = json!("edit");
        let reach = reach(vec![edit, finished("c1", "completed", &[])]);
        assert_eq!((reach.calls, reach.commands), (1, 0));
        assert_eq!(reach.folders, [""; 0]);
    }

    #[test]
    fn each_command_counts_with_the_boundary_of_the_process_that_ran_it() {
        let mut other = first_line()["boundary"].clone();
        other["writable"] = json!(["/work/project", "/srv/data"]);
        let mut reached = reach(vec![
            resumed(Some(&other)),
            ran("c1", "ls", &[]),
            resumed(None),
            ran("c2", "ls", &[]),
        ]);
        reached
            .folders
            .retain(|folder| !reached.own_folders.contains(folder));
        assert_eq!(reached.folders, ["/srv/data", "/var/cache"]);
        assert!(reached.network_known);

        other["sandbox"] = json!("outside");
        let unwatched = reach(vec![resumed(Some(&other)), ran("c1", "ls", &[])]);
        assert!(!unwatched.network_known);
        let no_command = reach(vec![resumed(Some(&other))]);
        assert!(no_command.network_known);
    }

    #[test]
    fn a_folder_the_user_opened_is_named_once_a_command_ran_after_the_yes() {
        let opens = json!({"type": "session_changed", "opened_folder": "/home/someone/Desktop"});
        let names_it = |entries: Vec<Value>, target: u64| {
            let reach = outside_reach(&record(entries), target, Path::new("/work/project"));
            let named = reach.folders.iter();
            named
                .filter(|name| *name == "/home/someone/Desktop")
                .count()
        };
        let command = || ran("c1", "ls", &[]);
        let twice = vec![opens.clone(), opens.clone(), command()];
        assert_eq!(names_it(twice, 0), 1);
        assert_eq!(names_it(vec![command(), opens.clone()], 0), 0);
        // The command ran before the line.
        assert_eq!(names_it(vec![opens, command()], 3), 0);
    }

    #[test]
    fn a_push_and_an_install_are_named_unless_they_never_began() {
        let called = |name: &str, input: Value, status: &str, took: Option<u64>| {
            let mut call = started("c1", &input);
            call["name"] = json!(name);
            let mut end = finished("c1", status, &[]);
            end["duration_ms"] = json!(took);
            reach(vec![call, end]).outside_calls
        };
        let pushed = |status, took| called("push", json!({"branch": "fix"}), status, took);
        let installed = called(
            "brew_install",
            json!({"formula": "jq"}),
            "completed",
            Some(5),
        );
        assert_eq!(installed[0].server.tool, "install of jq");
        let [call] = &pushed("completed", Some(5))[..] else {
            panic!("one push was made");
        };
        assert_eq!(call.server.name, "GitHub");
        assert_eq!(call.server.tool, "push of fix to origin");
        assert_eq!(call.outcome, CallOutcome::Done);
        assert_eq!(pushed("failed", None), []);
    }

    #[test]
    fn a_session_with_no_boundary_in_its_record_had_no_proxy() {
        let mut lines = record(vec![ran("c1", "ls", &[])]);
        let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
            panic!("line 0 is the manifest");
        };
        manifest.boundary = None;
        let reach = outside_reach(&lines, 0, Path::new("/work/project"));
        assert!(!reach.network_known);
        assert_eq!(reach.folders, [""; 0]);
    }
}
