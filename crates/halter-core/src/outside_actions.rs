//! What a session's commands may have changed that no rewind takes back, from its record.

use std::path::Path;

use crate::approval::{Decision, Question};
use crate::boundary::Boundary;
use crate::event::{Entry, Line, ToolStatus};
use crate::network_log::HOSTS_KEPT;
use crate::receipt::OutsideAction;
use crate::sandbox_setting::SandboxSetting;
use crate::tool_call::{Checked, check};

/// What a session did after one of its lines that reaches further than its workspace's files.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct OutsideReach {
    /// How many calls ran.
    pub(crate) calls: u32,
    /// How many of them were commands.
    pub(crate) commands: u32,
    /// The commands that reached a host, held a credential, ran after a question or were cut
    /// off, in the record's order.
    pub(crate) actions: Vec<OutsideAction>,
    /// The folders outside the workspace that the commands could write to, sorted.
    pub(crate) folders: Vec<String>,
    /// Those of `folders` that are Halter's own: the session's temporary folder, which goes when
    /// the session is closed, and the project's cache.
    pub(crate) own_folders: Vec<String>,
    /// Whether Halter's proxy counted the hosts that every command reached.
    pub(crate) network_known: bool,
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
    let mut asked = None;
    let mut allowed = None;
    // Calls run one at a time, so a command that a line has started ends before the next one.
    let mut running: Option<(&str, OutsideAction)> = None;
    for line in lines {
        match &line.entry {
            Entry::SessionResumed { boundary: own, .. } => boundary = own.as_deref().or(first),
            Entry::ApprovalRequested {
                call_id, question, ..
            } => {
                asked = match question {
                    Question::Command { .. } => Some(call_id),
                    Question::Hosts { .. } => None,
                };
            }
            Entry::ApprovalDecided {
                call_id, decision, ..
            } if asked == Some(call_id) => {
                allowed = (*decision == Decision::Allowed).then_some(call_id);
            }
            Entry::ToolCallStarted {
                call_id,
                name,
                input,
                ..
            } => {
                // A later call can have the same id, and its own question.
                let allowed_when_asked = allowed.take() == Some(call_id);
                if line.seq <= target {
                    continue;
                }
                reach.calls += 1;
                if let Checked::Shell {
                    command, grants, ..
                } = check(name, input)
                {
                    reach.commands += 1;
                    reach.network_known &= goes_through_the_proxy(boundary);
                    add_folders(&mut reach, boundary, workspace, session);
                    let action = OutsideAction {
                        call_seq: line.seq,
                        command,
                        hosts: Vec::new(),
                        requests_unnamed: 0,
                        credentials: grants,
                        allowed_when_asked,
                        cut_off: true,
                    };
                    running = Some((call_id, action));
                }
            }
            Entry::ToolCallFinished {
                call_id,
                status,
                network,
                ..
            } => {
                // A call that was allowed can still end before it starts.
                allowed = None;
                if let Some((_, mut action)) = running.take_if(|(id, _)| id == call_id) {
                    action.cut_off = *status == ToolStatus::Unknown;
                    if let Some(network) = network {
                        action.hosts.clone_from(&network.reached);
                        // Requests that were refused are among those left out. With room for
                        // more hosts, every one of them was.
                        if network.reached.len() >= HOSTS_KEPT {
                            action.requests_unnamed = network.left_out;
                        }
                    }
                    reach.actions.extend(worth_naming(action));
                }
            }
            _ => {}
        }
    }
    let unfinished = running.map(|(_, action)| action);
    reach.actions.extend(unfinished);
    reach.folders.sort();
    reach
}

/// A session with no boundary in its record had no sandbox.
fn goes_through_the_proxy(boundary: Option<&Boundary>) -> bool {
    boundary.is_some_and(|boundary| match boundary.sandbox {
        SandboxSetting::Os => true,
        SandboxSetting::Outside => false,
    })
}

/// Adds the folders outside the workspace that commands of the session with the id `session`
/// could write to. Halter's home is known by the session's temporary folder in it.
fn add_folders(
    reach: &mut OutsideReach,
    boundary: Option<&Boundary>,
    workspace: &Path,
    session: &str,
) {
    let writable = boundary.map_or(&[][..], |boundary| &boundary.writable);
    let temporary = Path::new("temp").join(session);
    let halter_home = writable
        .iter()
        .map(Path::new)
        .find(|folder| folder.ends_with(&temporary))
        .and_then(|folder| folder.ancestors().nth(2));
    for folder in writable {
        let path = Path::new(folder);
        if path.starts_with(workspace) || reach.folders.contains(folder) {
            continue;
        }
        reach.folders.push(folder.clone());
        if halter_home.is_some_and(|home| path.starts_with(home)) {
            reach.own_folders.push(folder.clone());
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
    use serde_json::{Value, json};

    use super::*;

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

    #[test]
    fn a_command_with_no_end_in_the_record_counts_as_cut_off() {
        let reach = reach(vec![started("c1", &json!({"command": "make"}))]);
        let cut_off = OutsideAction {
            cut_off: true,
            ..action(1, "make")
        };
        assert_eq!(reach.actions, [cut_off]);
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
