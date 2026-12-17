//! The line the program inside a Linux sandbox writes to say how bash ended.
//!
//! bubblewrap reports a death by signal as exit status 128 plus the signal, so a command that
//! ran `exit 143` and one stopped by SIGTERM look the same from outside. The program inside
//! sees bash's real wait status and writes it as one of these lines.
//!
//! bubblewrap's own first process inside the sandbox holds the status pipe too, and a command
//! can open it through `/proc/1/fd/2` and write a line of its own. So each line starts with a
//! key Halter makes for that one command and hands only to the program inside, and a line
//! without the key is not a status.

/// How bash ended inside a sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryStatus {
    /// bash exited with this code.
    Exited(i32),
    /// bash was ended by the signal with this number.
    Signalled(i32),
}

impl EntryStatus {
    /// The line that carries this status under `key`, ending in a line break.
    pub fn line(self, key: &str) -> String {
        match self {
            EntryStatus::Exited(code) => format!("{key} exited {code}\n"),
            EntryStatus::Signalled(signal) => format!("{key} signalled {signal}\n"),
        }
    }

    /// Reads the status written under `key` from everything written to the status pipe.
    ///
    /// The program inside writes the status last, so the status is the last line that starts
    /// with the key. A text with no such line is a message from bubblewrap or from the program
    /// inside, such as why the sandbox could not be set up, and comes back as the error,
    /// trimmed. Nothing written at all comes back as an empty error.
    pub fn read(text: &str, key: &str) -> Result<EntryStatus, String> {
        let text = text.trim_end();
        text.rsplit('\n')
            .filter_map(|line| line.strip_prefix(key)?.strip_prefix(' '))
            .find_map(parse_line)
            .ok_or_else(|| text.to_owned())
    }
}

fn parse_line(line: &str) -> Option<EntryStatus> {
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

    const KEY: &str = "0a1b2c";

    #[test]
    fn a_status_reads_back_as_itself() {
        for status in [
            EntryStatus::Exited(0),
            EntryStatus::Exited(143),
            EntryStatus::Signalled(15),
        ] {
            assert_eq!(EntryStatus::read(&status.line(KEY), KEY), Ok(status));
        }
    }

    #[test]
    fn a_message_from_bubblewrap_is_the_error() {
        let text = "bwrap: setting up uid map: Permission denied\n";
        assert_eq!(
            EntryStatus::read(text, KEY),
            Err("bwrap: setting up uid map: Permission denied".to_owned())
        );
    }

    #[test]
    fn a_warning_before_the_status_leaves_the_status() {
        let text = "bwrap: a warning\n0a1b2c exited 3\n";
        assert_eq!(EntryStatus::read(text, KEY), Ok(EntryStatus::Exited(3)));
    }

    #[test]
    fn a_line_after_the_status_leaves_the_status() {
        let text = "0a1b2c exited 3\nexited 0\n";
        assert_eq!(EntryStatus::read(text, KEY), Ok(EntryStatus::Exited(3)));
    }

    #[test]
    fn a_status_without_the_key_is_not_a_status() {
        for text in ["exited 0\n", "ffffff exited 0\n", "0a1b2cexited 0\n"] {
            assert_eq!(
                EntryStatus::read(text, KEY),
                Err(text.trim_end().to_owned()),
                "{text}"
            );
        }
    }

    #[test]
    fn nothing_written_is_an_empty_error() {
        assert_eq!(EntryStatus::read("", KEY), Err(String::new()));
    }

    #[test]
    fn a_line_of_another_shape_is_not_a_status() {
        for line in ["exited", "exited x", "stopped 9", "exited 1 2"] {
            let text = format!("{KEY} {line}");
            assert!(EntryStatus::read(&text, KEY).is_err(), "{line}");
        }
    }
}
