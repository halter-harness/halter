//! How a job's processes end on macOS when Halter gives no list of the computer's processes.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use halter_core::sandbox::seatbelt::{Network, PassedPipes, SANDBOX_EXEC, Seatbelt};

use super::{STARTS_SUCCESSORS, Started, lines_of_pipe, nothing_holds_it};
use crate::job::ENDLESS_STARTS;
use crate::server::Place;

/// Opens the pipes that Halter passes on, each for reading and writing. So none of them is ever
/// closed, and nobody answers on them. Then becomes the program that the arguments name.
const WITH_SILENT_PIPES: &str = "mkfifo status requests answers asks lists && \
    exec 5<>status 6<>requests 7<>answers 8<>asks 9<>lists && exec \"$@\"";

/// What names those pipes to the program inside the sandbox.
const PIPES: [&str; 4] = [
    "--pause-requests-fd=6",
    "--pause-answers-fd=7",
    "--process-asks-fd=8",
    "--process-lists-fd=9",
];

/// How long the processes may take to end, in milliseconds. The search gets three eighths of it, and
/// waits for a list for half of that. The rest is long enough for a computer that runs all tests at once.
const GRACE_MS: u128 = 6000;

#[test]
fn a_program_that_always_starts_its_successor_ends_when_no_list_comes() {
    let _turn = ENDLESS_STARTS.blocking_lock();
    let place = Place::new();
    let lines = lines_of_pipe(&place.path("work/held"));
    let entry = Path::new(env!("CARGO_BIN_EXE_halter"));
    let seatbelt = Seatbelt::new(&place.scratch.rules(), entry, Network::NONE);
    let mut arguments = seatbelt.arguments(
        GRACE_MS,
        PassedPipes {
            status: 5,
            pause: None,
            lists: None,
            members: None,
        },
    );
    let before_bash = arguments.len() - 1;
    arguments.splice(before_bash..before_bash, PIPES.map(Into::into));

    // Bash ends as soon as the program has left it, and then everything else is ended.
    let job = Command::new("bash")
        .args(["-c", WITH_SILENT_PIPES, "bash", SANDBOX_EXEC])
        .args(arguments)
        .args(["-c", STARTS_SUCCESSORS])
        .current_dir(place.path("work"))
        .stdin(Stdio::null())
        .spawn();
    let _job = Started(job.expect("bash starts"));

    let said = lines.recv_timeout(Duration::from_secs(3));
    assert_eq!(said.as_deref(), Ok("left"));
    nothing_holds_it(&lines);
}
