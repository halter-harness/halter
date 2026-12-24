//! Tells Halter which processes are in a job's macOS sandbox, so that it leads commands only to the
//! job's own servers.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};

use halter_core::sandbox::own_ports::{Place, QUESTION_BYTES, answer};
use nix::errno::Errno;
use nix::sys::signal::kill;
use nix::unistd::Pid;

use crate::inherited_files::take_pipe;

/// The file numbers of the pipes for this, when Halter named them.
#[derive(Debug, Clone, Copy, clap::Args)]
pub(crate) struct MemberNumbers {
    /// The file number of the pipe with Halter's questions.
    #[arg(long, value_name = "FD", requires = "member_answers_fd")]
    member_questions_fd: Option<i32>,
    /// The file number of the pipe for the answers.
    #[arg(long, value_name = "FD", requires = "member_questions_fd")]
    member_answers_fd: Option<i32>,
}

/// The pipes, open in this process alone.
pub(crate) struct MemberPipes {
    questions: File,
    answers: File,
}

impl MemberNumbers {
    /// Opens the pipes as files that no started program inherits, or gives none when Halter named
    /// none.
    pub(crate) fn take(self) -> Result<Option<MemberPipes>, String> {
        let (Some(questions), Some(answers)) = (self.member_questions_fd, self.member_answers_fd)
        else {
            return Ok(None);
        };
        Ok(Some(MemberPipes {
            questions: take_pipe(questions, OpenOptions::new().read(true))?,
            answers: take_pipe(answers, OpenOptions::new().write(true))?,
        }))
    }
}

impl MemberPipes {
    /// Answers each question until Halter closes the pipes.
    pub(crate) fn serve(mut self) {
        let mut question = [0; QUESTION_BYTES];
        while self.questions.read_exact(&mut question).is_ok() {
            if self
                .answers
                .write_all(&answer(question, place_of(question)))
                .is_err()
            {
                return;
            }
        }
    }
}

/// Where the process of `question` is. The profile lets this process signal none outside its sandbox.
fn place_of(question: [u8; QUESTION_BYTES]) -> Place {
    match i32::try_from(u32::from_ne_bytes(question)) {
        // A negative number and 0 stand for a group of processes.
        Ok(process) if process > 0 => match kill(Pid::from_raw(process), None) {
            Ok(()) => Place::Inside,
            Err(Errno::ESRCH) => Place::Gone,
            Err(_) => Place::Outside,
        },
        _ => Place::Outside,
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, id};

    use super::*;

    #[test]
    fn a_process_that_has_ended_counts_as_nobody_else_s() {
        let place = |process: u32| place_of(process.to_ne_bytes());
        assert_eq!(place(id()), Place::Inside);
        // The first process belongs to the system, so this one may not signal it.
        assert_eq!(place(1), Place::Outside);
        // It would be every process of the group.
        assert_eq!(place(0), Place::Outside);
        let mut ended = Command::new("/usr/bin/true").spawn().unwrap();
        ended.wait().unwrap();
        assert_eq!(place(ended.id()), Place::Gone);
    }
}
