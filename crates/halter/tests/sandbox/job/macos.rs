//! What only the macOS sandbox of a job does. It closes a file by its name, so a new file there
//! stays closed, and a name that leads somewhere else does not.

use std::fs;
use std::os::unix::fs::symlink;

use halter_core::tool::shell::Ending;

use super::{Gate, LOOK_PAUSE, job_shell, save_as_new, to_its_end};
use crate::local_server::{SERVED, local_server};
use crate::server::{NOT_SEEN, Place};
use crate::support::{SECRET, run};

#[tokio::test]
async fn a_hidden_file_that_is_saved_as_a_new_one_stays_hidden() {
    let mut place = Place::new();
    fs::write(place.path("work/.env"), SECRET).unwrap();
    fs::write(place.path("home/.netrc"), SECRET).unwrap();
    place.policy.hidden = vec![place.path("work/.env")];
    let gate = Gate::new(&place);
    let mut shell = job_shell(&place);
    let netrc = place.path("home/.netrc");
    let command = format!("{}; cat .env {} 2>&1", Gate::WAIT, netrc.display());
    let mut opened = None;
    let run = to_its_end(&mut shell, &command, async |_| {
        save_as_new(&place.path("work/.env"), SECRET);
        save_as_new(&netrc, SECRET);
        opened = Some(gate.open());
    })
    .await;
    assert_eq!(run.output.matches(NOT_SEEN).count(), 2, "{}", run.output);
    assert!(!run.output.contains(SECRET), "{}", run.output);
}

#[tokio::test]
async fn a_hidden_path_that_becomes_a_link_stops_the_job() {
    let mut place = Place::new();
    let hidden = place.path("work/.env");
    fs::write(&hidden, SECRET).unwrap();
    place.policy.hidden = vec![hidden.clone()];
    let mut shell = job_shell(&place);
    let run = to_its_end(&mut shell, "echo ready; sleep 60", async |clock| {
        fs::rename(&hidden, place.path("work/moved")).unwrap();
        symlink("moved", &hidden).unwrap();
        clock.advance_through_sleep(LOOK_PAUSE).await;
    })
    .await;
    let opened = hidden.canonicalize().unwrap().with_file_name(".env");
    assert_eq!(run.ending, Ending::ClosedFileOpened(opened));
}

#[tokio::test]
async fn a_job_reaches_a_server_on_this_machine_only_when_the_policy_opens_it() {
    let (server, _server) = local_server().await;
    let mut place = Place::new();
    let command = format!("curl -sS --noproxy '*' http://{server}/ 2>&1");
    let closed = run(&mut job_shell(&place), &command).await;
    place.policy.loopback = true;
    let open = run(&mut job_shell(&place), &command).await;
    assert!(!closed.output.contains(SERVED), "{}", closed.output);
    assert!(open.output.contains(SERVED), "{}", open.output);
}
