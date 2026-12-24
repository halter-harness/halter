//! The ports that a background job serves on macOS, where every program shares the computer's own
//! addresses.
//!
//! The job's profile lets its server listen on them, and a later command's profile lets that connect.
//! Halter doesn't sit in between. So before a command may connect, Halter looks which processes
//! listen on the port, and asks its program inside the job's sandbox whether they are in there. No
//! command is led to another program that took the port.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{self, PipeReader, PipeWriter, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::Stdio;
use std::sync::PoisonError;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::clock::Clock;
use crate::tool::shell::STARTING;

/// The system's program that lists which process has which port.
const LSOF: &str = "/usr/sbin/lsof";

/// How long that program may take, and the program inside a sandbox to answer.
const ANSWER_TIME: Duration = Duration::from_secs(2);

/// The flag that gives the program inside the file number of the pipe with Halter's questions.
const QUESTIONS_FD_FLAG: &str = "--member-questions-fd";

/// The flag that gives it the file number of the pipe for its answers.
const ANSWERS_FD_FLAG: &str = "--member-answers-fd";

/// How many bytes one question has: the number of a process.
pub const QUESTION_BYTES: usize = 4;

/// How many bytes one answer has: the question's, and one that says yes or no. An answer that nobody
/// waited for is told from the next one by the question in it.
const ANSWER_BYTES: usize = QUESTION_BYTES + 1;

/// The answer to `question` about a process that `is_inside` the sandbox or not.
pub fn answer(question: [u8; QUESTION_BYTES], is_inside: bool) -> [u8; ANSWER_BYTES] {
    let [a, b, c, d] = question;
    [a, b, c, d, u8::from(is_inside)]
}

/// The ports that one job serves, and the way to ask which processes are the job's.
#[derive(Debug)]
pub(crate) struct OwnPorts {
    ports: Vec<u16>,
    line: Mutex<MemberLine>,
}

/// Halter's ends of the pipes.
#[derive(Debug)]
struct MemberLine {
    questions: PipeWriter,
    answers: Receiver,
}

/// The ends for the program inside the sandbox.
#[derive(Debug)]
pub(crate) struct MemberPipes {
    questions: PipeReader,
    answers: PipeWriter,
}

/// The numbers of those two ends, as Halter has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberNumbers {
    questions: RawFd,
    answers: RawFd,
}

impl MemberNumbers {
    /// The arguments that name the pipes to the program inside.
    pub(crate) fn arguments(self) -> [OsString; 2] {
        [
            format!("{QUESTIONS_FD_FLAG}={}", self.questions).into(),
            format!("{ANSWERS_FD_FLAG}={}", self.answers).into(),
        ]
    }
}

impl MemberPipes {
    /// The numbers they have here.
    pub(crate) fn numbers(&self) -> MemberNumbers {
        MemberNumbers {
            questions: self.questions.as_raw_fd(),
            answers: self.answers.as_raw_fd(),
        }
    }

    /// The files to pass on at the numbers they have here.
    pub(crate) fn into_files(self) -> [OwnedFd; 2] {
        [self.questions.into(), self.answers.into()]
    }
}

impl OwnPorts {
    /// For a job that will serve `ports`, with the ends for the program inside its sandbox.
    pub(crate) fn new(ports: &[u16]) -> io::Result<(OwnPorts, MemberPipes)> {
        // The lock guards no data, so one a panicking thread left poisoned is still sound.
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let (questions_inside, questions) = io::pipe()?;
        let (answers, answers_inside) = io::pipe()?;
        let line = MemberLine {
            questions,
            answers: Receiver::from_owned_fd(answers.into())?,
        };
        let ports = OwnPorts {
            ports: ports.to_vec(),
            line: Mutex::new(line),
        };
        let inside = MemberPipes {
            questions: questions_inside,
            answers: answers_inside,
        };
        Ok((ports, inside))
    }

    /// Those of the ports on which processes of the job listen now, and no other process. There are
    /// none when that can't be found out.
    pub(crate) async fn answering(&self, clock: &impl Clock) -> BTreeSet<u16> {
        let look = async {
            let mut listeners = listeners_on(&self.ports).await.ok()?;
            let mut line = self.line.lock().await;
            let everyone: BTreeSet<u32> = listeners.values().flatten().copied().collect();
            let mut inside = BTreeSet::new();
            for process in everyone {
                if line.has(process).await.ok()? {
                    inside.insert(process);
                }
            }
            listeners.retain(|_, processes| processes.is_subset(&inside));
            Some(listeners.into_keys().collect())
        };
        tokio::select! {
            biased;
            ports = look => ports.unwrap_or_default(),
            () = clock.sleep(ANSWER_TIME) => BTreeSet::new(),
        }
    }
}

impl MemberLine {
    /// Whether the process with this number is in the sandbox. Fails once the program inside has
    /// ended.
    async fn has(&mut self, process: u32) -> io::Result<bool> {
        // A pipe takes tens of thousands of bytes before a write would wait.
        let question = process.to_ne_bytes();
        self.questions.write_all(&question)?;
        loop {
            // It is written at once, so it is here as a whole or not at all.
            let mut said = [0; ANSWER_BYTES];
            self.answers.read_exact(&mut said).await?;
            for is_inside in [true, false] {
                if said == answer(question, is_inside) {
                    return Ok(is_inside);
                }
            }
        }
    }
}

/// The processes of this user that listen on each of `ports`. A port that none has is left out.
async fn listeners_on(ports: &[u16]) -> io::Result<BTreeMap<u16, BTreeSet<u32>>> {
    let ports: Vec<String> = ports.iter().map(u16::to_string).collect();
    let mut lsof = Command::new(LSOF);
    lsof.args(["-nPwb", "-sTCP:LISTEN", "-Fpn"])
        .arg(format!("-iTCP:{}", ports.join(",")))
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    let child = {
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        lsof.spawn()?
    };
    // It fails when it finds none, and its output says the same.
    let output = child.wait_with_output().await?;
    Ok(read_listeners(&String::from_utf8_lossy(&output.stdout)))
}

/// Reads what the program prints: a line with `p` and a process, and then one with `n` and an
/// address for each of its sockets.
fn read_listeners(output: &str) -> BTreeMap<u16, BTreeSet<u32>> {
    let mut listeners: BTreeMap<u16, BTreeSet<u32>> = BTreeMap::new();
    let mut process = None;
    for line in output.lines() {
        if let Some(number) = line.strip_prefix('p') {
            process = number.parse().ok();
        } else if let Some(address) = line.strip_prefix('n')
            && let Some((_, port)) = address.rsplit_once(':')
            && let (Some(process), Ok(port)) = (process, port.parse())
        {
            listeners.entry(port).or_default().insert(process);
        }
    }
    listeners
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_port_comes_with_all_who_listen_there() {
        let output = "p120\nf7\nn127.0.0.1:5173\nf8\nn[::1]:3000\np64\nf3\nn*:5173\n";
        assert_eq!(
            read_listeners(output),
            BTreeMap::from([
                (3000, BTreeSet::from([120])),
                (5173, BTreeSet::from([64, 120])),
            ])
        );
        assert_eq!(read_listeners(""), BTreeMap::new());
    }
}
