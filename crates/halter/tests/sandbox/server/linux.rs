//! What only the Linux sandbox of a server does. It closes the file that is at a path when it
//! starts, and keeps a missing folder from being made with an empty file.

use std::fs;
use std::path::Path;

use halter_core::policy::{PolicyRule, ServerWorkspace, SourcedRule};

use super::{Place, Server, shown};
use crate::support::SECRET;

#[tokio::test]
async fn a_hidden_file_saved_as_a_new_file_or_made_later_is_told_of() {
    let mut place = Place::new();
    fs::write(place.path("work/.env"), SECRET).unwrap();
    let later = place.path("work/later.env");
    place.policy.hidden = vec![place.path("work/.env"), later.clone()];
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Read;
    let sandbox = place.sandbox(&settings).unwrap();
    let mut server = Server::start(&sandbox);
    assert_eq!(server.does("true").await, "0");
    assert_eq!(server.running.first_opened_path(), None);

    // As many editors save.
    fs::write(place.path("work/.env.new"), SECRET).unwrap();
    fs::rename(place.path("work/.env.new"), place.path("work/.env")).unwrap();
    assert_eq!(
        server.running.first_opened_path(),
        Some(place.path("work/.env").as_path())
    );
    server.end().await;

    let mut server = Server::start(&sandbox);
    server.go_to(&place.paths.workspace).await;
    let hidden = server.does("cat .env").await;
    assert!(hidden.contains("Permission denied"), "{hidden}");
    assert_eq!(server.running.first_opened_path(), None);
    fs::write(&later, SECRET).unwrap();
    assert_eq!(server.running.first_opened_path(), Some(later.as_path()));
    server.end().await;
}

#[tokio::test]
async fn a_protected_file_that_the_user_replaced_is_told_of() {
    let mut place = Place::new();
    place.policy.rules = vec![SourcedRule {
        rule: PolicyRule::Frozen("notes.txt".into()),
        from: place.path("home/.halter/policy.toml"),
    }];
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let mut server = place.start_in_workspace(&settings).await;
    let written = server.does("echo changed > notes.txt").await;
    assert!(written.contains("Read-only file system"), "{written}");
    assert_eq!(server.running.first_opened_path(), None);

    fs::write(place.path("work/new"), "the user's\n").unwrap();
    fs::rename(place.path("work/new"), place.path("work/notes.txt")).unwrap();
    assert_eq!(
        server.running.first_opened_path(),
        Some(place.path("work/notes.txt").as_path())
    );
    server.end().await;
}

#[tokio::test]
async fn a_running_server_that_cannot_write_the_workspace_leaves_nothing_of_a_command_there() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Read;
    let mut server = place.start_in_workspace(&settings).await;
    assert_eq!(server.does("true").await, "0");
    // The command keeps the folder from being made with an empty file, which goes with it.
    let there = place.command("ls -A .halter").await;
    assert!(there.contains("exit code 0"), "{there}");
    assert!(!place.path("work/.halter").exists());
    server.end().await;
}

#[tokio::test]
async fn a_command_that_ends_opens_nothing_to_a_server_that_may_write_the_workspace() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let mut server = place.start_in_workspace(&settings).await;
    assert_eq!(server.does("true").await, "0");
    // Both keep the folder from being made with the same empty file.
    place.command("true").await;
    assert_eq!(server.running.first_opened_path(), None);
    let made = server.does("rm -f .halter; mkdir .halter").await;
    assert!(made.contains("File exists"), "{made}");
    server.end().await;
    assert!(!place.path("work/.halter").exists());
}

#[tokio::test]
async fn a_server_finds_no_other_folder_of_the_machine_by_name() {
    let place = Place::new();
    let mut server = place.start(&place.settings());
    let home = server
        .does(&format!("ls -A {}", shown(&place.path("home"))))
        .await;
    // Its own temporary folder lies in Halter's home, which shows nothing else.
    assert_eq!(home, ".halter\nserver\n0");
    let top = server.does("ls -A /").await;
    for folder in ["home", "root", "var", "opt", "srv", "mnt"] {
        let holds_the_test = place.path("").starts_with(Path::new("/").join(folder));
        assert!(
            holds_the_test || !top.lines().any(|line| line == folder),
            "{top}"
        );
    }
    server.end().await;
}
