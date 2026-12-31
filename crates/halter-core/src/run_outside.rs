//! The tool that runs a command again outside the sandbox, behind the thin wall. Only the mode bypass
//! has it.
//!
//! The session lets a call through when the same command has just failed in the sandbox, Halter can read
//! it, and neither a refuse rule nor a hook of the user's is against it.

use std::ffi::OsString;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::added_tool::{
    AddedTool, CallEnding, OwnTool, RunTool, RunningCall, StopCall, ToolAnswer, ToolRunner,
};
use crate::clock::Clock;
use crate::event::{Entry, Line};
use crate::program_outside::{Printed, ProgramEnd, run_program};
use crate::sandbox::thin_wall::ThinWall;
use crate::tool::ToolSpec;
use crate::tool::shell::{Ending, TimeLimit, exit_ending, model_text};
use crate::tool_call::{Checked, SHELL_DEFAULT_SECONDS, SHELL_MOST_SECONDS, check};
use crate::tool_word::ToolWord;

/// The name the model calls the tool by.
pub const RUN_OUTSIDE: &str = "run_outside";

/// The result of a call whose command did not fail in the sandbox before.
pub(crate) const REFUSED_NOT_TRIED: &str = "Halter refused this call: the last run of this command in \
    the shell did not end with a failure, or there was none. Run it in the shell first. If it fails there \
    because of the sandbox, call this again with the same command, word for word.";

/// The result of a call whose command can't be read before it runs.
pub(crate) const REFUSED_UNREADABLE: &str = "Halter refused this call: it can't tell from the words of \
    this command what it runs, and such a command stays in the sandbox. Write out what it builds as it \
    runs, or run its parts one by one.";

/// The result of a call in a session that is not in the mode bypass.
pub(crate) const REFUSED_NOT_IN_BYPASS: &str = "Halter refused this call: commands run outside the \
    sandbox only in bypass mode, and this session is in another one now. Go on without it, or tell the \
    user what you need.";

/// What stands before an output whose start is not held any more.
const START_LEFT_OUT: &str = "(The start of the output is left out.)";

/// Joins the errors of the command to its output, in the order they come.
const ONE_OUTPUT: &str = r#"exec bash -c -- "$1" bash 2>&1"#;

/// A command as the model asks for it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OutsideInput {
    pub(crate) command: String,
    timeout_seconds: Option<u64>,
}

impl OutsideInput {
    /// What `input` asks for, or what is wrong with it.
    pub(crate) fn read(input: &Value) -> Result<OutsideInput, String> {
        let asked = OutsideInput::deserialize(input).map_err(|error| error.to_string())?;
        if (1..=SHELL_MOST_SECONDS).contains(&asked.seconds()) {
            Ok(asked)
        } else {
            Err(format!(
                "timeout_seconds must be from 1 to {SHELL_MOST_SECONDS}"
            ))
        }
    }

    fn seconds(&self) -> u64 {
        self.timeout_seconds.unwrap_or(SHELL_DEFAULT_SECONDS)
    }
}

/// The command that a call to the tool `name` with `input` runs outside, if it is such a call.
pub(crate) fn command_outside(name: &str, input: &Value) -> Option<String> {
    if name != RUN_OUTSIDE {
        return None;
    }
    let asked = OutsideInput::read(input).ok()?;
    Some(asked.command)
}

/// What the model is told of the tool.
pub(crate) fn tool_spec() -> ToolSpec {
    let mut input_schema = json!({
        "type": "object",
        "properties": {
            "command": {"type": "string"},
            "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": SHELL_MOST_SECONDS}
        },
        "required": ["command"],
        "additionalProperties": false
    });
    // A request's hash covers the bytes of the specs, so their fields have one order.
    input_schema.sort_all_objects();
    ToolSpec {
        name: RUN_OUTSIDE.to_owned(),
        description: "Run a shell command again outside the sandbox, with the user's own files, logins \
            and network. Use it only when the same command, word for word, has just failed in the shell \
            because the sandbox kept it from something. Nothing undoes what it changes outside the \
            project. It starts in the project folder. Everything it starts ends with it. It can't use \
            sudo and, on a Mac, open an app. The time limit is 120 seconds unless timeout_seconds sets another, up to 3600."
            .to_owned(),
        input_schema,
    }
}

/// Whether the last run of `command` in the shell that the record's `lines` tell of failed.
pub(crate) fn has_just_failed(lines: &[Line], command: &str) -> bool {
    let mut running: Option<&str> = None;
    let mut has_failed = false;
    for line in lines {
        match &line.entry {
            Entry::ToolCallStarted {
                call_id,
                name,
                input,
                ..
            } => {
                running = None;
                if let Checked::Shell { command: ran, .. } = check(name, input)
                    && ran == command
                {
                    running = Some(call_id);
                    has_failed = false;
                }
            }
            Entry::ToolCallFinished {
                call_id, exit_code, ..
            } if running.take_if(|id| *id == call_id.as_str()).is_some() => {
                // One that never started, was stopped or took too long was not kept from anything.
                has_failed = exit_code.is_some_and(|code| code != 0);
            }
            _ => {}
        }
    }
    has_failed
}

/// Runs commands outside the sandbox.
#[derive(Debug)]
pub struct OutsideCommands<C> {
    wall: ThinWall,
    workspace: PathBuf,
    environment: Vec<(OsString, OsString)>,
    clock: C,
}

impl<C: Clock + Debug + 'static> OutsideCommands<C> {
    /// Those that start in `workspace` behind `wall`, with the variables `current` but for the ones named
    /// in `hidden`, such as the one that holds the model's key.
    pub fn new(
        wall: ThinWall,
        workspace: &Path,
        current: impl IntoIterator<Item = (OsString, OsString)>,
        hidden: &[String],
        clock: C,
    ) -> OutsideCommands<C> {
        let shown = current
            .into_iter()
            .filter(|(name, _)| !hidden.iter().any(|hidden| name == hidden.as_str()));
        OutsideCommands {
            wall,
            workspace: workspace.to_owned(),
            // Nobody could answer Git's question for a password.
            environment: shown
                .chain([("GIT_TERMINAL_PROMPT".into(), "0".into())])
                .collect(),
            clock,
        }
    }

    /// The tool for a session in the mode bypass.
    pub fn tool(self) -> AddedTool {
        AddedTool {
            spec: tool_spec(),
            server: None,
            own: Some(OwnTool::RunOutside),
            word: ToolWord::Ask,
            writes_workspace: true,
            limit: Duration::from_secs(SHELL_MOST_SECONDS),
            runner: ToolRunner::Tool(Arc::new(self)),
        }
    }

    /// Runs the command `asked` for as [`RunTool::run`] says.
    async fn end_of(
        &self,
        asked: &OutsideInput,
        time_left: Duration,
        stop: StopCall<'_>,
    ) -> CallEnding {
        let own_limit = Duration::from_secs(asked.seconds());
        let limit = own_limit.min(time_left);
        let mut command = self.wall.command(Path::new("sh"));
        command
            .args(["-c", ONE_OUTPUT, "sh", &asked.command])
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .current_dir(&self.workspace);
        let mut printed = Printed::default();
        let started = self.clock.awake();
        let ending = match run_program(command, limit, stop, &self.clock, &mut printed).await {
            ProgramEnd::Ended(status) => exit_ending(Ok(status)),
            ProgramEnd::NotStarted(error) => {
                let why = format!("The command could not be started: {error}.");
                return CallEnding::NotSent { why };
            }
            ProgramEnd::Stopped => {
                let why = "The user stopped this command.".to_owned();
                return CallEnding::NoAnswer { why };
            }
            ProgramEnd::TooLong if time_left < own_limit => {
                Ending::TimedOut(TimeLimit::PromptTime(limit))
            }
            ProgramEnd::TooLong => Ending::TimedOut(TimeLimit::Command(limit)),
        };
        let mut output = printed.text();
        if printed.is_cut() {
            output.insert_str(0, &format!("{START_LEFT_OUT}\n"));
        }
        let lasted = self.clock.awake().saturating_sub(started);
        let text = model_text(&ending, lasted, &output);
        match ending {
            Ending::Exited(exit_code) => CallEnding::CommandEnded { text, exit_code },
            _ => CallEnding::Answered {
                text,
                is_error: true,
            },
        }
    }
}

impl<C: Clock + Debug + 'static> RunTool for OutsideCommands<C> {
    fn run<'a>(
        &'a self,
        _name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let ending = match OutsideInput::read(input) {
                Ok(asked) => self.end_of(&asked, limit, stop).await,
                Err(why) => CallEnding::NotSent { why },
            };
            ToolAnswer {
                ending,
                files: Vec::new(),
                outside_text: false,
                addresses: Vec::new(),
                network: None,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record with a call to `name` that runs `command`, and how it ended.
    fn ran(name: &str, command: &str, status: &str, exit_code: Option<i32>) -> Vec<Line> {
        let lines = json!([
            {"seq": 1, "ts": "2026-03-04T14:02:03.000Z", "type": "tool_call_started", "call_id": "c1",
                "name": name, "input": {"command": command}, "before_sha256": null,
                "after_sha256": null},
            {"seq": 2, "ts": "2026-03-04T14:02:04.000Z", "type": "tool_call_finished", "call_id": "c1",
                "status": status, "output": "", "exit_code": exit_code, "duration_ms": 1,
                "bytes_left_out": 0},
        ]);
        serde_json::from_value(lines).unwrap()
    }

    #[test]
    fn only_the_last_run_of_the_very_command_counts() {
        let failed = || ran("shell", "./deploy.sh", "completed", Some(1));
        assert!(has_just_failed(&failed(), "./deploy.sh"));
        assert!(!has_just_failed(&failed(), "./deploy.sh --all"));
        assert!(!has_just_failed(&[], "./deploy.sh"));
        let other = ran("shell", "ls", "completed", Some(0));
        assert!(has_just_failed(&[failed(), other].concat(), "./deploy.sh"));
        let worked = ran("shell", "./deploy.sh", "completed", Some(0));
        assert!(!has_just_failed(
            &[failed(), worked].concat(),
            "./deploy.sh"
        ));
        // It still runs.
        let running = failed()[..1].to_vec();
        assert!(!has_just_failed(
            &[failed(), running].concat(),
            "./deploy.sh"
        ));
    }

    #[test]
    fn a_run_that_the_sandbox_had_no_part_in_does_not_count() {
        for (name, status, exit_code) in [
            ("shell", "failed", None),
            ("shell", "cancelled", None),
            ("shell", "unknown", None),
            (RUN_OUTSIDE, "completed", Some(1)),
        ] {
            let lines = ran(name, "./deploy.sh", status, exit_code);
            assert!(
                !has_just_failed(&lines, "./deploy.sh"),
                "{name}: {status} {exit_code:?}"
            );
        }
    }

    #[test]
    fn a_call_names_a_command_and_a_limit_within_the_shells() {
        let read = |input: Value| OutsideInput::read(&input);
        assert_eq!(read(json!({"command": "ls"})).unwrap().seconds(), 120);
        let most = json!({"command": "ls", "timeout_seconds": 3600});
        assert_eq!(read(most).unwrap().seconds(), 3600);
        for wrong in [
            json!({"command": "ls", "timeout_seconds": 0}),
            json!({"command": "ls", "timeout_seconds": 3601}),
            json!({"command": "ls", "grants": ["DEPLOY_TOKEN"]}),
            json!({"timeout_seconds": 5}),
        ] {
            assert!(read(wrong.clone()).is_err(), "{wrong}");
        }
    }
}
