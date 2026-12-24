//! The ports that a background job serves on macOS, where every program shares the computer's own
//! addresses.
//!
//! The job's profile lets its server listen on them, and a later command's profile lets that connect.
//! Halter doesn't sit in between. So before a command may connect, Halter looks which processes
//! listen on the port, and asks its program inside the job's sandbox whether they are in there. No
//! command is led to another program that took the port.
//!
//! One that runs already keeps the ports it started with, whoever takes them later, and so does a
//! job, also with the ports it serves itself.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{self, PipeReader, PipeWriter, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::{Output, Stdio};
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

/// The system's program that lists every socket, also those of other users, without their processes.
const NETSTAT: &str = "/usr/sbin/netstat";

/// How long the two may take, and the program inside a sandbox to answer.
const ANSWER_TIME: Duration = Duration::from_secs(4);

/// The flag that gives the program inside the file number of the pipe with Halter's questions.
const QUESTIONS_FD_FLAG: &str = "--member-questions-fd";

/// The flag that gives it the file number of the pipe for its answers.
const ANSWERS_FD_FLAG: &str = "--member-answers-fd";

/// How many bytes one question has: the number of a process.
pub const QUESTION_BYTES: usize = 4;

/// How many bytes one answer has: the question's, and one for the [`Place`]. An answer that nobody
/// waited for is told from the next one by the question in it.
const ANSWER_BYTES: usize = QUESTION_BYTES + 1;

/// Where a process is, seen from inside a sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In the same sandbox.
    Inside,
    /// Anywhere else.
    Outside,
    /// Nowhere, since it has ended.
    Gone,
}

/// The answer to `question` about a process that is at `place`.
pub fn answer(question: [u8; QUESTION_BYTES], place: Place) -> [u8; ANSWER_BYTES] {
    let [a, b, c, d] = question;
    let place = match place {
        Place::Inside => 0,
        Place::Outside => 1,
        Place::Gone => 2,
    };
    [a, b, c, d, place]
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

    /// Those of the ports on which processes of the job listen now, and no other process. It is none
    /// when that can't be found out.
    pub(crate) async fn answering(&self, clock: &impl Clock) -> Option<BTreeSet<u16>> {
        let look = async {
            let sockets = listening_sockets().await.ok()?;
            let listeners = listeners_on(&self.ports).await.ok()?;
            let mut line = self.line.lock().await;
            let mut places = BTreeMap::new();
            for process in listeners.values().flat_map(|found| &found.processes) {
                if places.contains_key(process) {
                    continue;
                }
                let Ok(place) = line.place_of(*process).await else {
                    // The job has ended, so whoever listens is not in it.
                    return Some(BTreeSet::new());
                };
                places.insert(*process, place);
            }
            Some(only_from_inside(&listeners, &sockets, &places))
        };
        within_answer_time(look, clock).await
    }
}

/// The ports of this computer that anybody listens on, at whichever address. It is none when that
/// can't be found out.
pub(crate) async fn ports_in_use(clock: &impl Clock) -> Option<BTreeSet<u16>> {
    let look = async { Some(listening_sockets().await.ok()?.into_keys().collect()) };
    within_answer_time(look, clock).await
}

async fn within_answer_time<T>(
    look: impl Future<Output = Option<T>>,
    clock: &impl Clock,
) -> Option<T> {
    tokio::select! {
        biased;
        found = look => found,
        () = clock.sleep(ANSWER_TIME) => None,
    }
}

impl MemberLine {
    /// Where the process with this number is. Fails once the program inside has ended.
    async fn place_of(&mut self, process: u32) -> io::Result<Place> {
        // A pipe takes tens of thousands of bytes before a write would wait.
        let question = process.to_ne_bytes();
        self.questions.write_all(&question)?;
        loop {
            // It is written at once, so it is here as a whole or not at all.
            let mut said = [0; ANSWER_BYTES];
            self.answers.read_exact(&mut said).await?;
            for place in [Place::Inside, Place::Outside, Place::Gone] {
                if said == answer(question, place) {
                    return Ok(place);
                }
            }
        }
    }
}

/// Who listens on one port, as far as this user may know.
#[derive(Debug, Default, PartialEq, Eq)]
struct Listeners {
    /// The sockets, each by the name that the system gives it.
    sockets: BTreeSet<String>,
    /// The processes that have one of them. A process that starts another shares its own.
    processes: BTreeSet<u32>,
}

/// The ports of `listeners` that a process in the sandbox listens on, and nobody else. `places` says
/// where each process is. `sockets` counts all that listen on each port, so one more than
/// `listeners` has is another user's.
fn only_from_inside(
    listeners: &BTreeMap<u16, Listeners>,
    sockets: &BTreeMap<u16, usize>,
    places: &BTreeMap<u32, Place>,
) -> BTreeSet<u16> {
    let is_the_job_s = |port: &u16, found: &Listeners| {
        let are_at = |place| {
            let mut processes = found.processes.iter();
            processes.any(|process| places.get(process) == Some(&place))
        };
        sockets.get(port) == Some(&found.sockets.len())
            && are_at(Place::Inside)
            && !are_at(Place::Outside)
    };
    let ours = listeners
        .iter()
        .filter(|(port, found)| is_the_job_s(port, found));
    ours.map(|(port, _)| *port).collect()
}

/// Who listens on each of `ports`, of this user's processes. A port that none has is left out.
async fn listeners_on(ports: &[u16]) -> io::Result<BTreeMap<u16, Listeners>> {
    let ports: Vec<String> = ports.iter().map(u16::to_string).collect();
    let mut lsof = Command::new(LSOF);
    lsof.args(["-nPwb", "-sTCP:LISTEN", "-Fpdn"])
        .arg(format!("-iTCP:{}", ports.join(",")));
    told_by_lsof(&output_of(&mut lsof).await?)
}

fn told_by_lsof(output: &Output) -> io::Result<BTreeMap<u16, Listeners>> {
    // It ends with 1 also when one of the ports has no listener, and then it has no error to tell.
    let found_what_there_is = output.status.code() == Some(1) && output.stderr.is_empty();
    if !output.status.success() && !found_what_there_is {
        return Err(failed(LSOF, output));
    }
    Ok(read_listeners(&String::from_utf8_lossy(&output.stdout)))
}

/// How many sockets listen on each port, those of other users too.
async fn listening_sockets() -> io::Result<BTreeMap<u16, usize>> {
    let mut netstat = Command::new(NETSTAT);
    let output = output_of(netstat.args(["-anW", "-p", "tcp"])).await?;
    if !output.status.success() {
        return Err(failed(NETSTAT, &output));
    }
    Ok(count_sockets(&String::from_utf8_lossy(&output.stdout)))
}

fn failed(program: &str, output: &Output) -> io::Error {
    io::Error::other(format!("{program} failed: {}", output.status))
}

/// What `program` prints, and how it ended. It gets no environment and no input, and is stopped when
/// nobody waits for it any more.
async fn output_of(program: &mut Command) -> io::Result<Output> {
    program
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    let child = {
        // The lock guards no data, so one a panicking thread left poisoned is still sound.
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        program.spawn()?
    };
    child.wait_with_output().await
}

/// Reads what `lsof` prints: a line with `p` and a process, and then for each of its sockets one with
/// `d` and the socket's own name and one with `n` and its address.
fn read_listeners(output: &str) -> BTreeMap<u16, Listeners> {
    let mut listeners: BTreeMap<u16, Listeners> = BTreeMap::new();
    let mut process = None;
    let mut socket = "";
    for line in output.lines() {
        if let Some(number) = line.strip_prefix('p') {
            process = number.parse().ok();
        } else if let Some(name) = line.strip_prefix('d') {
            socket = name;
        } else if let Some(address) = line.strip_prefix('n')
            && let Some((_, port)) = address.rsplit_once(':')
            && let (Some(process), Ok(port)) = (process, port.parse())
        {
            let found = listeners.entry(port).or_default();
            found.processes.insert(process);
            found.sockets.insert(socket.to_owned());
        }
    }
    listeners
}

/// Reads what `netstat` prints and counts the sockets that listen on each port. The fourth word of a
/// line is the address, with a dot before the port.
fn count_sockets(output: &str) -> BTreeMap<u16, usize> {
    let mut sockets = BTreeMap::new();
    let listening = output
        .lines()
        .filter(|line| line.split_whitespace().any(|word| word == "LISTEN"));
    for line in listening {
        let address = line.split_whitespace().nth(3).unwrap_or_default();
        if let Some((_, port)) = address.rsplit_once('.')
            && let Ok(port) = port.parse::<u16>()
        {
            *sockets.entry(port).or_default() += 1;
        }
    }
    sockets
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    use super::*;

    fn listeners(sockets: &[&str], processes: &[u32]) -> Listeners {
        Listeners {
            sockets: sockets.iter().map(|socket| (*socket).to_owned()).collect(),
            processes: processes.iter().copied().collect(),
        }
    }

    #[test]
    fn a_failure_of_lsof_is_told_from_a_port_that_nobody_has() {
        let ended = |code: i32, error: &str| Output {
            status: ExitStatus::from_raw(code << 8),
            stdout: Vec::new(),
            stderr: error.as_bytes().to_vec(),
        };
        let nobody = told_by_lsof(&ended(1, ""));
        assert!(nobody.is_ok_and(|listeners| listeners.is_empty()));
        assert!(told_by_lsof(&ended(1, "lsof: no such option")).is_err());
        assert!(told_by_lsof(&ended(2, "")).is_err());
    }

    #[test]
    fn each_port_comes_with_all_who_listen_there() {
        let output = "p120\nf7\nd0xa1\nn127.0.0.1:5173\nf8\nd0xa2\nn[::1]:3000\n\
                      p64\nf3\nd0xa3\nn*:5173\np65\nf3\nd0xa3\nn*:5173\n";
        assert_eq!(
            read_listeners(output),
            BTreeMap::from([
                (3000, listeners(&["0xa2"], &[120])),
                (5173, listeners(&["0xa1", "0xa3"], &[64, 65, 120])),
            ])
        );
        assert_eq!(read_listeners(""), BTreeMap::new());
    }

    #[test]
    fn only_sockets_that_listen_are_counted() {
        let output = "Active Internet connections (including servers)\n\
             Proto Recv-Q Send-Q  Local Address     Foreign Address      (state)\n\
             tcp4       0      0  127.0.0.1.5173    127.0.0.1.50100      ESTABLISHED\n\
             tcp4       0      0  127.0.0.1.5173    *.*                  LISTEN\n\
             tcp6       0      0  ::1.5173          *.*                  LISTEN\n\
             tcp46      0      0  *.3000            *.*                  LISTEN\n";
        assert_eq!(
            count_sockets(output),
            BTreeMap::from([(3000, 1), (5173, 2)])
        );
    }

    #[test]
    fn a_port_is_the_job_s_only_while_nobody_else_listens_there() {
        let places = BTreeMap::from([(1, Place::Inside), (2, Place::Outside), (3, Place::Gone)]);
        let is_ours = |processes: &[u32], sockets: usize| {
            let found = BTreeMap::from([(5173, listeners(&["0xa1"], processes))]);
            let sockets = BTreeMap::from([(5173, sockets)]);
            !only_from_inside(&found, &sockets, &places).is_empty()
        };
        assert!(is_ours(&[1], 1));
        // A process that the server had started and that ended between two looks.
        assert!(is_ours(&[1, 3], 1));
        assert!(!is_ours(&[1, 2], 1));
        assert!(!is_ours(&[3], 1));
        // A socket of another user's shows without its process.
        assert!(!is_ours(&[1], 2));
    }
}
