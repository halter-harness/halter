//! Tells Halter which processes are in a job's macOS sandbox, so that it leads commands only to the
//! job's own servers.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};

use halter_core::sandbox::own_ports::{QUESTION_BYTES, answer};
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
                .write_all(&answer(question, is_inside(question)))
                .is_err()
            {
                return;
            }
        }
    }
}

/// Whether the process of `question` is in this process's sandbox: the profile lets it signal no
/// other.
fn is_inside(question: [u8; QUESTION_BYTES]) -> bool {
    // A negative number and 0 stand for a group of processes.
    i32::try_from(u32::from_ne_bytes(question))
        .is_ok_and(|process| process > 0 && kill(Pid::from_raw(process), None).is_ok())
}
