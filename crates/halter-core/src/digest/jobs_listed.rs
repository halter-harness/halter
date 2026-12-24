//! The items about background jobs in the list of a digest.

use std::collections::BTreeMap;

use crate::cut_text::one_line;
use crate::job_ending::JobEnding;

/// How many characters of a job's command an item holds, and of how the job ended.
const COMMAND_CHARACTERS: usize = 110;
const END_CHARACTERS: usize = 300;

/// The jobs that the path has started so far.
#[derive(Default)]
pub(super) struct JobsListed {
    /// Their commands, by number.
    commands: BTreeMap<u32, String>,
}

impl JobsListed {
    /// The item for the line `seq`, which started a job.
    pub(super) fn started(&mut self, seq: u64, job: u32, command: &str) -> String {
        let command = one_line(command, COMMAND_CHARACTERS);
        let item = format!("#{seq} job {job} started: {command}\n");
        self.commands.insert(job, command);
        item
    }

    /// The item for the line `seq`, which tells how a job ended. There is none for a job whose
    /// start the path does not hold: the user went back to before it.
    pub(super) fn ended(
        &self,
        seq: u64,
        job: u32,
        ending: &JobEnding,
        ran_ms: Option<u64>,
    ) -> Option<String> {
        let command = self.commands.get(&job)?;
        let end = end(ending, ran_ms);
        Some(format!("#{seq} job {job} `{command}` {end}\n"))
    }
}

/// How a job ended, with an exit code in the form that a command's has.
fn end(ending: &JobEnding, ran_ms: Option<u64>) -> String {
    if let JobEnding::Exited {
        exit_code: Some(code),
        ..
    } = ending
    {
        return format!("→ exit {code}");
    }
    // A path or a reason in it can hold a line break.
    one_line(&ending.words(ran_ms), END_CHARACTERS)
}
