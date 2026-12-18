//! What the program inside a sandbox writes on its status pipe, and how Halter reads it.
//!
//! On macOS the program's own exit cannot carry the status, since the kill that ends the
//! command's last processes ends the program too. The rest of this note is about Linux.
//!
//! bubblewrap reports a death by signal as exit status 128 plus the signal, so a command that
//! ran `exit 143` and one stopped by SIGTERM look the same from outside. The program inside
//! sees bash's real wait status and writes it on a pipe of its own. bubblewrap's first process
//! inside the sandbox closes every file but the standard three, so this pipe and the stop pipe
//! are held inside only by the program, which no command can look into. A command can write
//! to bubblewrap's standard error, so nothing on it is taken for a status.

/// The flag that gives the program inside the file number of its status pipe: it writes,
/// Halter reads.
///
/// The pipes keep the numbers they have in Halter, and the program is told them. Moving a pipe
/// onto a fixed number in the new process could close the pipe the standard library uses to
/// report a program that failed to start, which then looks as though it started.
pub(crate) const STATUS_FD_FLAG: &str = "--status-fd";

/// The flag that gives the program inside the file number of its stop pipe: Halter closes its
/// end to ask for a stop, and the kernel closes it when Halter dies.
pub(crate) const STOP_FD_FLAG: &str = "--stop-fd";

/// The line written before bash starts, so a sandbox that ends with no status is known to have
/// run its command.
pub const STARTED_LINE: &str = "started\n";

/// How bash ended inside a sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryStatus {
    /// bash exited with this code.
    Exited(i32),
    /// bash was ended by the signal with this number.
    Signalled(i32),
}

impl EntryStatus {
    /// The line that carries this status, ending in a line break.
    pub fn line(self) -> String {
        match self {
            EntryStatus::Exited(code) => format!("exited {code}\n"),
            EntryStatus::Signalled(signal) => format!("signalled {signal}\n"),
        }
    }
}

/// Everything the status pipe said about one sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryReport {
    /// Nothing: the program inside never got as far as starting bash.
    NotStarted,
    /// bash started, and no status followed: the program inside was killed.
    Started,
    /// bash could not be started, for this reason.
    Failed(String),
    /// bash ended this way.
    Ended(EntryStatus),
}

impl EntryReport {
    /// The line that says bash could not be started, ending in a line break.
    pub fn failed_line(reason: &str) -> String {
        format!("failed {}\n", reason.replace('\n', " "))
    }

    /// Reads everything written to the status pipe. The last line that is an end or a failure
    /// wins; a line of another shape is skipped.
    pub fn read(text: &str) -> EntryReport {
        let mut report = EntryReport::NotStarted;
        for line in text.lines() {
            if line == STARTED_LINE.trim_end() {
                if report == EntryReport::NotStarted {
                    report = EntryReport::Started;
                }
            } else if let Some(reason) = line.strip_prefix("failed ") {
                report = EntryReport::Failed(reason.to_owned());
            } else if let Some(status) = parse_status(line) {
                report = EntryReport::Ended(status);
            }
        }
        report
    }
}

fn parse_status(line: &str) -> Option<EntryStatus> {
    let (kind, number) = line.split_once(' ')?;
    let number: i32 = number.parse().ok()?;
    match kind {
        "exited" => Some(EntryStatus::Exited(number)),
        "signalled" => Some(EntryStatus::Signalled(number)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_reads_back_as_itself() {
        for status in [
            EntryStatus::Exited(0),
            EntryStatus::Exited(143),
            EntryStatus::Signalled(15),
        ] {
            let text = format!("{STARTED_LINE}{}", status.line());
            assert_eq!(EntryReport::read(&text), EntryReport::Ended(status));
        }
    }

    #[test]
    fn nothing_written_is_not_started() {
        assert_eq!(EntryReport::read(""), EntryReport::NotStarted);
    }

    #[test]
    fn a_start_with_no_end_is_started() {
        assert_eq!(EntryReport::read(STARTED_LINE), EntryReport::Started);
    }

    #[test]
    fn a_failure_reads_back_on_one_line() {
        let text = format!(
            "{STARTED_LINE}{}",
            EntryReport::failed_line("no bash\nhere")
        );
        assert_eq!(
            EntryReport::read(&text),
            EntryReport::Failed("no bash here".to_owned())
        );
    }

    #[test]
    fn a_line_of_another_shape_is_not_a_status() {
        for line in ["exited", "exited x", "stopped 9", "exited 1 2"] {
            let text = format!("{STARTED_LINE}{line}\n");
            assert_eq!(EntryReport::read(&text), EntryReport::Started, "{line}");
        }
    }
}
