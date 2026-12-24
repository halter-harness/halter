//! The system's list of processes, for the program inside a job's macOS sandbox.
//!
//! The sandbox keeps that list closed, and to ask about every number that a process can have takes
//! too long once several jobs do so at the same time. So Halter reads the list outside, and hands in
//! nothing but the numbers. The program inside finds out which of them are in its sandbox: the
//! profile lets it signal no other.

use std::convert::Infallible;
use std::ffi::OsString;
use std::future::pending;
use std::io::{self, ErrorKind, PipeReader, PipeWriter, Read};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::Stdio;
use std::sync::PoisonError;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::pipe::{Receiver, Sender};
use tokio::process::Command;

use crate::clock::Clock;
use crate::tool::shell::STARTING;

/// The system's program that lists the processes.
const PS: &str = "/bin/ps";

/// How long that program may take.
const LIST_TIME: Duration = Duration::from_secs(1);

/// The flag that gives the program inside the file number of the pipe on which it asks.
const ASKS_FD_FLAG: &str = "--process-asks-fd";

/// The flag that gives it the file number of the pipe with the lists.
const LISTS_FD_FLAG: &str = "--process-lists-fd";

/// How many bytes hold one number.
const NUMBER_BYTES: usize = 4;

/// Halter's ends of the pipes, for one job.
#[derive(Debug)]
pub(crate) struct ProcessLister {
    asks: Receiver,
    lists: Sender,
}

/// The ends for the program inside.
#[derive(Debug)]
pub(crate) struct ListPipes {
    asks: PipeWriter,
    lists: PipeReader,
}

/// The numbers of those two ends, as Halter has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListNumbers {
    asks: RawFd,
    lists: RawFd,
}

/// Makes the pipes for one job. The caller holds the lock on starting processes.
pub(crate) fn list_pipes() -> io::Result<(ProcessLister, ListPipes)> {
    let (asks, asks_inside) = io::pipe()?;
    let (lists_inside, lists) = io::pipe()?;
    let lister = ProcessLister {
        asks: Receiver::from_owned_fd(asks.into())?,
        lists: Sender::from_owned_fd(lists.into())?,
    };
    let pipes = ListPipes {
        asks: asks_inside,
        lists: lists_inside,
    };
    Ok((lister, pipes))
}

impl ListNumbers {
    /// The arguments that name the pipes to the program inside.
    pub(crate) fn arguments(self) -> [OsString; 2] {
        [
            format!("{ASKS_FD_FLAG}={}", self.asks).into(),
            format!("{LISTS_FD_FLAG}={}", self.lists).into(),
        ]
    }
}

impl ListPipes {
    /// The numbers they have here.
    pub(crate) fn numbers(&self) -> ListNumbers {
        ListNumbers {
            asks: self.asks.as_raw_fd(),
            lists: self.lists.as_raw_fd(),
        }
    }

    /// The files to pass on at the numbers they have here.
    pub(crate) fn into_files(self) -> [OwnedFd; 2] {
        [self.asks.into(), self.lists.into()]
    }
}

impl ProcessLister {
    /// Gives the program inside a new list each time it asks with a byte of its own choice. The list
    /// is empty when it can't be read. This never resolves: once that program has ended, there is
    /// nothing left to do.
    pub(crate) async fn serve(mut self, clock: &impl Clock) -> Infallible {
        while let Ok(ask) = self.asks.read_u8().await {
            let numbers = tokio::select! {
                biased;
                numbers = every_process() => numbers.unwrap_or_default(),
                () = clock.sleep(LIST_TIME) => Vec::new(),
            };
            if self.lists.write_all(&list(ask, &numbers)).await.is_err() {
                break;
            }
        }
        pending().await
    }
}

/// The numbers of all processes on this computer.
async fn every_process() -> io::Result<Vec<u32>> {
    let mut ps = Command::new(PS);
    ps.args(["-A", "-o", "pid="])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    let child = {
        // The lock guards no data, so one a panicking thread left poisoned is still sound.
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        ps.spawn()?
    };
    let output = child.wait_with_output().await?;
    Ok(read_numbers(&String::from_utf8_lossy(&output.stdout)))
}

/// Reads what the program prints, a number on each line. Any other line makes the list one that
/// can't be read, so it is empty.
fn read_numbers(output: &str) -> Vec<u32> {
    let numbers: Result<_, _> = output.lines().map(|line| line.trim().parse()).collect();
    numbers.unwrap_or_default()
}

/// The bytes that give the program inside these numbers for its `ask`.
fn list(ask: u8, numbers: &[u32]) -> Vec<u8> {
    let count = u32::try_from(numbers.len()).expect("a system has fewer processes than that");
    let mut bytes = vec![ask];
    bytes.extend(count.to_ne_bytes());
    bytes.extend(numbers.iter().flat_map(|number| number.to_ne_bytes()));
    bytes
}

/// Reads the next list from Halter, and the ask that it is for.
///
/// # Errors
///
/// Fails when Halter has closed the pipe before the end of the list.
pub fn read_list(mut lists: impl Read) -> io::Result<(u8, Vec<u32>)> {
    let mut ask = [0];
    lists.read_exact(&mut ask)?;
    let mut count = [0; NUMBER_BYTES];
    lists.read_exact(&mut count)?;
    let most = u64::from(u32::from_ne_bytes(count)) * NUMBER_BYTES as u64;
    let mut bytes = Vec::new();
    if lists.take(most).read_to_end(&mut bytes)? as u64 != most {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    let (numbers, _) = bytes.as_chunks();
    let numbers = numbers.iter().map(|number| u32::from_ne_bytes(*number));
    Ok((ask[0], numbers.collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_read_as_it_was_written_and_the_next_one_after_it() {
        let mut bytes = list(7, &[1, 99_999, 256]);
        bytes.extend(list(8, &[]));
        let mut lists = bytes.as_slice();

        assert_eq!(read_list(&mut lists).unwrap(), (7, vec![1, 99_999, 256]));
        assert_eq!(read_list(&mut lists).unwrap(), (8, Vec::new()));
        assert!(read_list(&mut lists).is_err());
        assert!(read_list(&bytes[..9]).is_err());
    }

    #[test]
    fn a_line_that_is_no_number_leaves_no_list() {
        assert_eq!(read_numbers("    1\n  310\n99998\n"), [1, 310, 99_998]);
        assert_eq!(read_numbers("    1\nps: something is wrong\n"), [0; 0]);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn each_ask_gets_a_list_with_every_process_in_it() {
        use std::io::Write;

        use jiff::Timestamp;

        use crate::clock::ManualClock;

        let (lister, mut inside) = {
            let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
            list_pipes().unwrap()
        };
        inside.asks.write_all(&[3, 4]).unwrap();
        let read = tokio::task::spawn_blocking(move || {
            [read_list(&mut inside.lists), read_list(&mut inside.lists)]
        });
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let lists = tokio::select! {
            never = lister.serve(&clock) => match never {},
            lists = read => lists.unwrap(),
        };

        for (list, ask) in lists.into_iter().zip([3, 4]) {
            let (answered, numbers) = list.unwrap();
            assert_eq!(answered, ask);
            assert!(numbers.contains(&1));
            assert!(numbers.contains(&std::process::id()));
        }
    }
}
