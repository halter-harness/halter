//! The commands of a session that were cut off while they held a credential, which may already
//! have run, so the gate asks before one runs again.

use jiff::Timestamp;

use crate::event::{Entry, Line, ToolStatus};
use crate::tool_call::{Checked, check};

/// A command that was running when Halter stopped and that held at least one credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CutOffCommand {
    /// The command, as the model wrote it.
    pub(crate) command: String,
    /// The credentials its call listed, and those of an earlier run of the same command that was
    /// cut off and never settled. Never empty.
    pub(crate) grants: Vec<String>,
    /// When its last run that was cut off started.
    pub(crate) started_at: Timestamp,
}

/// The commands in `lines` that were cut off while they held a credential, oldest first.
///
/// One leaves the list when the same command starts again with every credential it held, since
/// the gate asked before that start. A start with fewer settles nothing: it can't have done
/// what the credential allows. Every line counts, also those on a branch a rewind left: a
/// rewind restores files, and what the command did elsewhere stays done.
pub(crate) fn cut_off_commands(lines: &[Line]) -> Vec<CutOffCommand> {
    let mut cut_off: Vec<CutOffCommand> = Vec::new();
    // Calls run one at a time, so the last one started is the one that can be cut off.
    let mut running: Option<(&str, CutOffCommand)> = None;
    for line in lines {
        if let Entry::ToolCallStarted {
            call_id,
            name,
            input,
            ..
        } = &line.entry
        {
            running = None;
            if let Checked::Shell {
                command,
                grants: listed,
                ..
            } = check(name, input)
            {
                let mut grants: Vec<String> = Vec::new();
                for name in listed.names {
                    if !grants.contains(&name) {
                        grants.push(name);
                    }
                }
                cut_off.retain(|earlier| {
                    earlier.command != command
                        || !earlier.grants.iter().all(|name| grants.contains(name))
                });
                let started = CutOffCommand {
                    command,
                    grants,
                    started_at: line.ts,
                };
                running = Some((call_id, started));
            }
        } else if let Entry::ToolCallFinished {
            call_id, status, ..
        } = &line.entry
            && let Some((_, mut ended)) = running.take_if(|(id, _)| id == call_id)
            && *status == ToolStatus::Unknown
        {
            let same = |earlier: &mut CutOffCommand| earlier.command == ended.command;
            for earlier in cut_off.extract_if(.., same) {
                let more = earlier.grants.into_iter();
                let new: Vec<String> = more.filter(|name| !ended.grants.contains(name)).collect();
                ended.grants.extend(new);
            }
            if !ended.grants.is_empty() {
                cut_off.push(ended);
            }
        }
    }
    cut_off
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const DEPLOY: &str = "./deploy.sh production";

    fn started(call_id: &str, name: &str, input: serde_json::Value) -> Entry {
        Entry::ToolCallStarted {
            call_id: call_id.to_owned(),
            name: name.to_owned(),
            input: Box::new(input),
            before_sha256: None,
            after_sha256: None,
            workspace_before: None,
            server: None,
            cannot_write_workspace: false,
            settled_by: None,
        }
    }

    fn deploy(call_id: &str, grants: &[&str]) -> Entry {
        let input = json!({"command": DEPLOY, "grants": grants});
        started(call_id, "shell", input)
    }

    fn finished(call_id: &str, status: ToolStatus) -> Entry {
        crate::session::finished(call_id.to_owned(), status, String::new())
    }

    /// The lines of `entries`, one a second from the start of 1970.
    fn lines(entries: Vec<Entry>) -> Vec<Line> {
        entries
            .into_iter()
            .zip(0..)
            .map(|(entry, seq): (Entry, u64)| Line {
                seq,
                parent: seq.checked_sub(1),
                ts: Timestamp::from_second(seq.try_into().expect("a small number"))
                    .expect("a second in range"),
                entry,
            })
            .collect()
    }

    fn cut_off_at(second: i64, grants: &[&str]) -> CutOffCommand {
        CutOffCommand {
            command: DEPLOY.to_owned(),
            grants: grants.iter().map(|name| (*name).to_owned()).collect(),
            started_at: Timestamp::from_second(second).expect("a second in range"),
        }
    }

    #[test]
    fn a_cut_off_command_that_held_a_credential_is_listed_with_its_start() {
        let lines = lines(vec![
            deploy("a", &["OTHER_TOKEN"]),
            finished("a", ToolStatus::Completed),
            deploy("b", &["DEPLOY_TOKEN", "CI_TOKEN", "DEPLOY_TOKEN"]),
            finished("b", ToolStatus::Unknown),
        ]);
        let expected = cut_off_at(2, &["DEPLOY_TOKEN", "CI_TOKEN"]);
        assert_eq!(cut_off_commands(&lines), [expected]);
    }

    #[test]
    fn a_command_that_ended_or_held_no_credential_is_not_listed() {
        let statuses = [
            ToolStatus::Completed,
            ToolStatus::Failed,
            ToolStatus::TimedOut,
            ToolStatus::Cancelled,
        ];
        for status in statuses {
            let ended = lines(vec![deploy("a", &["CI_TOKEN"]), finished("a", status)]);
            assert_eq!(cut_off_commands(&ended), [], "{status:?}");
        }
        let without = lines(vec![deploy("a", &[]), finished("a", ToolStatus::Unknown)]);
        assert_eq!(cut_off_commands(&without), []);
        let edit = json!({"path": "a.txt", "old_string": "a", "new_string": "b"});
        let edited = lines(vec![
            started("a", "edit", edit),
            finished("a", ToolStatus::Unknown),
        ]);
        assert_eq!(cut_off_commands(&edited), []);
    }

    #[test]
    fn a_call_that_never_started_does_not_end_the_running_one() {
        let lines = lines(vec![
            deploy("a", &["CI_TOKEN"]),
            finished("b", ToolStatus::Unknown),
            finished("a", ToolStatus::Unknown),
        ]);
        assert_eq!(cut_off_commands(&lines), [cut_off_at(0, &["CI_TOKEN"])]);
    }

    #[test]
    fn a_command_that_started_again_leaves_the_list_until_it_is_cut_off_again() {
        let mut entries = vec![
            deploy("a", &["CI_TOKEN"]),
            finished("a", ToolStatus::Unknown),
            deploy("b", &["CI_TOKEN"]),
        ];
        assert_eq!(cut_off_commands(&lines(entries.clone())), []);
        entries.push(finished("b", ToolStatus::Unknown));
        assert_eq!(
            cut_off_commands(&lines(entries)),
            [cut_off_at(2, &["CI_TOKEN"])]
        );
    }

    #[test]
    fn a_start_without_the_credential_settles_nothing() {
        let mut entries = vec![
            deploy("a", &["CI_TOKEN", "DEPLOY_TOKEN"]),
            finished("a", ToolStatus::Unknown),
            deploy("b", &["DEPLOY_TOKEN"]),
            finished("b", ToolStatus::Completed),
        ];
        assert_eq!(
            cut_off_commands(&lines(entries.clone())),
            [cut_off_at(0, &["CI_TOKEN", "DEPLOY_TOKEN"])]
        );

        // Cut off again, it is one command that still may have run with each of them.
        entries.extend([
            deploy("c", &["DEPLOY_TOKEN", "OTHER_TOKEN"]),
            finished("c", ToolStatus::Unknown),
        ]);
        let held = ["DEPLOY_TOKEN", "OTHER_TOKEN", "CI_TOKEN"];
        assert_eq!(cut_off_commands(&lines(entries)), [cut_off_at(4, &held)]);
    }

    #[test]
    fn a_cut_off_command_on_a_branch_a_rewind_left_still_counts() {
        let mut lines = lines(vec![
            finished("first", ToolStatus::Completed),
            deploy("a", &["CI_TOKEN"]),
            finished("a", ToolStatus::Unknown),
            finished("later", ToolStatus::Completed),
        ]);
        lines[3].parent = Some(0);
        assert_eq!(cut_off_commands(&lines), [cut_off_at(1, &["CI_TOKEN"])]);
    }
}
