//! What the model is told of the job tool, and what one call to it asks for.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::sandbox::bubblewrap::BRIDGE_PORT;
use crate::sandbox::job_ports::MOST_PORTS;
use crate::tool::ToolSpec;

/// The name of the tool.
pub const JOB: &str = "job";

/// The longest one wait may last. A provider keeps a conversation in its cache for 5 minutes after
/// its last use, and the model's reply needs a part of the fifth.
pub(crate) const LONGEST_WAIT: Duration = Duration::from_secs(240);

/// The first port that a program may serve without special rights.
const LOWEST_PORT: u16 = 1024;

/// The longest text a wait may look for, in bytes.
const LONGEST_UNTIL: usize = 1000;

const DESCRIPTION: &str = "Start a command that keeps running while you work, wait for it, or stop \
    it. Use it for a server, a watcher or a run you can work beside, and use shell for anything \
    that ends within a couple of minutes. start runs command with bash in the project's root \
    folder and returns after 5 seconds, or sooner when the command ends, with the job's number and \
    its first output. Name each port that it serves in ports, or nothing can reach it. start then \
    returns once all of them answer, or after 30 seconds, and later commands and the user's browser \
    reach them on localhost. wait returns when the job ends, when the text in until appears in output you \
    have not seen yet, or after seconds, which is 240 unless you set fewer. Never use sleep to wait \
    for a job. stop ends everything the job started. Each result has the output since the last \
    one, shortened in the middle when it is long. A job has no time limit, gets no credential and \
    no keyboard input, and cannot write in .git. It stands still while a command runs that the user \
    allowed or that gets a credential, and such a command does not reach its ports. At most 5 run at once, and all of them stop when \
    the session ends.";

/// The tool as the model sees it.
pub(crate) fn job_spec() -> ToolSpec {
    ToolSpec {
        name: JOB.to_owned(),
        description: DESCRIPTION.to_owned(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["start", "wait", "stop"]},
                "command": {"type": "string", "description": "For start."},
                "ports": {
                    "type": "array", "maxItems": MOST_PORTS,
                    "items": {"type": "integer", "minimum": LOWEST_PORT, "maximum": u16::MAX},
                    "description": "For start: the ports the command serves on localhost."
                },
                "job": {"type": "integer", "minimum": 1, "description": "For wait and stop."},
                "until": {"type": "string", "description": "For wait."},
                "seconds": {
                    "type": "integer", "minimum": 1, "maximum": LONGEST_WAIT.as_secs(),
                    "description": "For wait."
                }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
    }
}

/// What a call with `input` asks for, for a screen, such as `Wait for job 2`. None when the tool
/// refuses that input.
pub fn asked_for(input: &Value) -> Option<String> {
    let words = match JobInput::read(input).ok()? {
        JobInput::Start { command, .. } => format!("Start job: {command}"),
        JobInput::Wait {
            job,
            until: Some(text),
            ..
        } => format!("Wait for job {job} to print {text:?}"),
        JobInput::Wait {
            job, until: None, ..
        } => format!("Wait for job {job}"),
        JobInput::Stop { job } => format!("Stop job {job}"),
    };
    Some(words)
}

/// The ports that a call to the tool `name` with `input` has a job serve. Empty for any other call
/// and for an input that the tool refuses.
pub fn served_ports(name: &str, input: &Value) -> Vec<u16> {
    if name != JOB {
        return Vec::new();
    }
    match JobInput::read(input) {
        Ok(JobInput::Start { ports, .. }) => ports,
        Ok(JobInput::Wait { .. } | JobInput::Stop { .. }) | Err(_) => Vec::new(),
    }
}

/// What a call asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum JobInput {
    /// Start a job that runs this command.
    Start {
        /// The command.
        command: String,
        /// The ports that it serves.
        ports: Vec<u16>,
    },
    /// Wait for a job.
    Wait {
        /// The job's number.
        job: u32,
        /// The text in its output that ends the wait, if any.
        until: Option<String>,
        /// How long to wait at most.
        limit: Duration,
    },
    /// Stop a job.
    Stop {
        /// The job's number.
        job: u32,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Start,
    Wait,
    Stop,
}

/// The input as the model writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    action: Action,
    command: Option<String>,
    ports: Option<Vec<u16>>,
    job: Option<u32>,
    until: Option<String>,
    seconds: Option<u64>,
}

impl JobInput {
    /// Reads the input of a call. Fails with what is wrong with it, in words for the model.
    pub(crate) fn read(input: &Value) -> Result<JobInput, String> {
        // A list would be read as the fields in their order, and whoever judges the call looks for
        // them by name.
        if !input.is_object() {
            return Err("it is not a JSON object".to_owned());
        }
        let written = Written::deserialize(input).map_err(|error| error.to_string())?;
        match written {
            Written {
                action: Action::Start,
                command: Some(command),
                ports,
                job: None,
                until: None,
                seconds: None,
            } => Ok(JobInput::Start {
                command,
                ports: ports.map_or(Ok(Vec::new()), checked_ports)?,
            }),
            Written {
                action: Action::Start,
                ..
            } => Err("start takes command, and may take ports".to_owned()),
            Written {
                action: Action::Wait,
                command: None,
                ports: None,
                job: Some(job),
                until,
                seconds,
            } => Ok(JobInput::Wait {
                job,
                until: until.map(checked_until).transpose()?,
                limit: seconds.map_or(Ok(LONGEST_WAIT), checked_wait)?,
            }),
            Written {
                action: Action::Wait,
                ..
            } => Err("wait takes job, and may take until and seconds".to_owned()),
            Written {
                action: Action::Stop,
                command: None,
                ports: None,
                job: Some(job),
                until: None,
                seconds: None,
            } => Ok(JobInput::Stop { job }),
            Written {
                action: Action::Stop,
                ..
            } => Err("stop takes job and nothing else".to_owned()),
        }
    }
}

fn checked_ports(ports: Vec<u16>) -> Result<Vec<u16>, String> {
    if ports.len() > MOST_PORTS {
        return Err(format!("a job serves at most {MOST_PORTS} ports"));
    }
    for (index, port) in ports.iter().enumerate() {
        if *port < LOWEST_PORT {
            return Err(format!("port {port} is below {LOWEST_PORT}"));
        }
        if *port == BRIDGE_PORT {
            return Err(format!("port {port} is taken by Halter's proxy"));
        }
        if ports[..index].contains(port) {
            return Err(format!("port {port} is there twice"));
        }
    }
    Ok(ports)
}

fn checked_until(until: String) -> Result<String, String> {
    if until.is_empty() || until.len() > LONGEST_UNTIL {
        return Err(format!("until must have 1 to {LONGEST_UNTIL} bytes"));
    }
    Ok(until)
}

fn checked_wait(seconds: u64) -> Result<Duration, String> {
    let most = LONGEST_WAIT.as_secs();
    if !(1..=most).contains(&seconds) {
        return Err(format!("seconds must be from 1 to {most}"));
    }
    Ok(Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_action_takes_its_own_fields() {
        let wait = |until: Option<&str>, seconds| JobInput::Wait {
            job: 2,
            until: until.map(str::to_owned),
            limit: Duration::from_secs(seconds),
        };
        let start = JobInput::Start {
            command: "make".to_owned(),
            ports: Vec::new(),
        };
        let serving = JobInput::Start {
            command: "make".to_owned(),
            ports: vec![1024, 65535, 3127, 3129],
        };
        let longest = "x".repeat(LONGEST_UNTIL);
        for (input, asked) in [
            (json!({"action": "start", "command": "make"}), start),
            (
                json!({"action": "start", "command": "make", "ports": [1024, 65535, 3127, 3129]}),
                serving,
            ),
            (json!({"action": "wait", "job": 2}), wait(None, 240)),
            (
                json!({"action": "wait", "job": 2, "until": "ready", "seconds": 1}),
                wait(Some("ready"), 1),
            ),
            (
                json!({"action": "wait", "job": 2, "until": longest}),
                wait(Some(&longest), 240),
            ),
            (
                json!({"action": "stop", "job": 2}),
                JobInput::Stop { job: 2 },
            ),
        ] {
            assert_eq!(JobInput::read(&input), Ok(asked));
        }
    }

    #[test]
    fn only_the_start_of_a_job_serves_ports() {
        let start = json!({"action": "start", "command": "make", "ports": [8000, 9000]});
        assert_eq!(served_ports(JOB, &start), [8000, 9000]);
        for (name, input) in [
            ("shell", start),
            (JOB, json!({"action": "start", "command": "make"})),
            (
                JOB,
                json!({"action": "start", "command": "make", "ports": [80]}),
            ),
            (JOB, json!({"action": "wait", "job": 1})),
            (JOB, json!({"action": "stop", "job": 1})),
        ] {
            assert!(served_ports(name, &input).is_empty(), "{name} {input}");
        }
    }

    #[test]
    fn an_input_that_fits_no_action_is_refused_with_what_the_action_takes() {
        let long = "x".repeat(LONGEST_UNTIL + 1);
        for (input, why) in [
            (json!({"action": "start"}), "start takes command"),
            (
                json!({"action": "start", "command": "make", "job": 1}),
                "start takes command",
            ),
            (
                json!({"action": "start", "command": "make", "ports": [1023]}),
                "port 1023 is below 1024",
            ),
            (
                json!({"action": "start", "command": "make", "ports": [3128]}),
                "port 3128 is taken by Halter's proxy",
            ),
            (
                json!({"action": "start", "command": "make", "ports": [8000, 9000, 8000]}),
                "port 8000 is there twice",
            ),
            (
                json!({"action": "start", "command": "make", "ports": [1, 2, 3, 4, 5]}),
                "a job serves at most 4 ports",
            ),
            (json!({"action": "wait"}), "wait takes job"),
            (
                json!({"action": "wait", "job": 1, "ports": [8000]}),
                "wait takes job",
            ),
            (
                json!({"action": "stop", "job": 1, "ports": [8000]}),
                "stop takes job",
            ),
            (
                json!({"action": "wait", "job": 1, "command": "make"}),
                "wait takes job",
            ),
            (json!({"action": "stop"}), "stop takes job"),
            (
                json!({"action": "stop", "job": 1, "seconds": 5}),
                "stop takes job",
            ),
            (
                json!({"action": "wait", "job": 1, "seconds": 0}),
                "seconds must be from 1 to 240",
            ),
            (
                json!({"action": "wait", "job": 1, "seconds": 241}),
                "seconds must be from 1 to 240",
            ),
            (
                json!({"action": "wait", "job": 1, "until": ""}),
                "until must have 1 to 1000 bytes",
            ),
            (
                json!({"action": "wait", "job": 1, "until": long}),
                "until must have 1 to 1000 bytes",
            ),
            (json!({"action": "pause", "job": 1}), "unknown variant"),
            (
                json!(["start", "make", null, null, null]),
                "it is not a JSON object",
            ),
            (json!({"action": "stop", "id": 1}), "unknown field"),
        ] {
            let refusal = JobInput::read(&input).unwrap_err();
            assert!(refusal.starts_with(why), "{refusal}");
        }
    }

    #[test]
    fn a_screen_says_what_a_call_asks_for() {
        for (input, words) in [
            (
                json!({"action": "start", "command": "npm run dev"}),
                Some("Start job: npm run dev"),
            ),
            (json!({"action": "wait", "job": 2}), Some("Wait for job 2")),
            (
                json!({"action": "wait", "job": 2, "until": "ready", "seconds": 5}),
                Some("Wait for job 2 to print \"ready\""),
            ),
            (json!({"action": "stop", "job": 2}), Some("Stop job 2")),
            (json!({"action": "stop"}), None),
        ] {
            assert_eq!(asked_for(&input).as_deref(), words);
        }
    }
}
