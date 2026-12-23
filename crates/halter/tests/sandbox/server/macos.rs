//! What only the macOS sandbox of a server does. Its rules go by the names of paths.

use std::fs;

use halter_core::policy::ServerWorkspace;

use super::{NOT_SEEN, NOT_WRITTEN, Place, shown};
use crate::support::SECRET;

#[tokio::test]
async fn a_hidden_file_saved_as_a_new_file_or_made_later_stays_hidden() {
    let mut place = Place::new();
    fs::write(place.path("work/.env"), SECRET).unwrap();
    let later = place.path("work/later.env");
    place.policy.hidden = vec![place.path("work/.env"), later.clone()];
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Read;
    let mut server = place.start_in_workspace(&settings).await;

    // As many editors save.
    fs::write(place.path("work/.env.new"), SECRET).unwrap();
    fs::rename(place.path("work/.env.new"), place.path("work/.env")).unwrap();
    fs::write(&later, SECRET).unwrap();
    for file in [".env", "later.env"] {
        let read = server.does(&format!("cat {file}")).await;
        assert!(read.contains(NOT_SEEN), "{read}");
    }
    assert_eq!(server.running.first_opened_path(), None);
    server.end().await;
}

#[tokio::test]
async fn a_server_that_may_write_the_workspace_makes_no_folder_of_halters_there() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let mut server = place.start_in_workspace(&settings).await;
    let made = server.does("mkdir .halter").await;
    assert!(made.contains(NOT_WRITTEN), "{made}");
    server.end().await;
}

#[tokio::test]
async fn a_server_lists_and_starts_nothing_outside_its_files() {
    let place = Place::new();
    let other = place.path("home/other");
    fs::copy("/bin/echo", &other).unwrap();
    let mut server = place.start(&place.settings());
    // The user's files have a second name on the disk they lie on.
    let on_the_disk = format!("/System/Volumes/Data{}", place.path("home").display());
    for folder in [
        &shown(&place.path("home")),
        "/Users",
        "/Applications",
        &on_the_disk,
    ] {
        let listed = server.does(&format!("ls {folder}")).await;
        assert!(listed.contains(NOT_SEEN), "{folder}: {listed}");
    }
    let started = server.does(&format!("{} started", shown(&other))).await;
    assert!(started.contains(NOT_SEEN), "{started}");
    server.end().await;
}
