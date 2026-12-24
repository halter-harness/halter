//! What only Linux does: it watches folders one by one, and may not be able to watch one.

use halter_core::clock::ManualClock;
use halter_core::workspace_watch::REPORT_LIMIT;
use jiff::Timestamp;
use nix::fcntl::{AT_FDCWD, OFlag, openat};
use nix::sys::stat::{Mode, mkdirat};

use super::*;

/// Makes `count` folders, one in the other, below `top`. Their path gets too long to be used.
fn nest_folders(top: &Path, name: &str, count: usize) {
    let mut folder =
        openat(AT_FDCWD, top, OFlag::O_DIRECTORY, Mode::empty()).expect("the folder is there");
    for _ in 0..count {
        mkdirat(&folder, name, Mode::S_IRWXU).expect("the folder can be made");
        folder =
            openat(&folder, name, OFlag::O_DIRECTORY, Mode::empty()).expect("it was just made");
    }
}

#[tokio::test]
async fn a_folder_that_cannot_be_watched_is_named_until_it_is_gone() {
    let workspace = Workspace::new();
    workspace.make_folder("top/other");
    let name = "n".repeat(250);
    nest_folders(&workspace.at("top"), &name, 20);
    let watch = workspace.watch().await;

    let not_watched = watch.not_watched();
    assert_eq!(not_watched.len(), 1, "{not_watched:?}");
    assert!(not_watched[0].is_in(&paths(&["top"])[0]));
    assert_eq!(not_watched[0].as_path().file_name().unwrap(), name.as_str());
    workspace.write("top/other/file.txt", "");
    assert_told(&watch, &["top/other/file.txt"]).await;

    fs::remove_dir_all(workspace.at("top")).unwrap();
    told(&watch).await;
    assert_eq!(watch.not_watched(), []);
}

/// macOS watches the path of the folder for markers and not the folder, so it tells of them all.
#[tokio::test]
async fn changes_that_could_not_be_asked_for_are_told_the_next_time() {
    let workspace = Workspace::new();
    let watch = workspace.watch().await;
    workspace.write("file.txt", "");
    // The markers now go to a folder that nobody watches.
    let aside = workspace.root.join("aside");
    fs::rename(workspace.markers(), &aside).unwrap();
    fs::create_dir(workspace.markers()).unwrap();

    let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
    let (failed, ()) = tokio::join!(
        watch.changes(&clock),
        clock.advance_through_sleep(REPORT_LIMIT)
    );
    assert_eq!(failed, Err(WatchFailure::NothingReported));
    assert_eq!(fs::read_dir(workspace.markers()).unwrap().count(), 0);

    fs::remove_dir(workspace.markers()).unwrap();
    fs::rename(&aside, workspace.markers()).unwrap();
    assert_told(&watch, &["file.txt"]).await;
    assert_eq!(fs::read_dir(workspace.markers()).unwrap().count(), 0);
}

#[tokio::test]
async fn a_folder_of_a_new_git_folder_is_not_watched() {
    let workspace = Workspace::new();
    let watch = workspace.watch().await;
    workspace.make_folder(".git");
    told(&watch).await;

    workspace.make_folder(".git/objects");
    assert_told(&watch, &[".git/objects"]).await;
    workspace.write(".git/objects/aa", "");
    assert_told(&watch, &[]).await;

    workspace.set_mode(".git/objects", 0o700);
    assert_told(&watch, &[".git/objects"]).await;
    workspace.write(".git/objects/bb", "");
    assert_told(&watch, &[]).await;
}

#[tokio::test]
async fn folders_in_one_that_could_only_be_listed_are_watched_once_it_opens() {
    let workspace = Workspace::new();
    workspace.make_folder("listed/inner/deep");
    workspace.make_folder("other");
    workspace.set_mode("listed", 0o444);
    if fs::metadata(workspace.at("listed/inner")).is_ok() {
        // This user may enter every folder, so none is closed to them.
        return;
    }
    let watch = workspace.watch().await;
    assert_eq!(watch.not_watched(), []);

    // It can have been open in between.
    workspace.set_mode("other", 0o700);
    workspace.set_mode("listed", 0o440);
    let expected = Changes {
        changed: paths(&["listed/inner"]),
        permissions: paths(&["listed", "other"]),
        ..Changes::default()
    };
    assert_eq!(told(&watch).await, expected);

    workspace.set_mode("listed", 0o755);
    let expected = Changes {
        changed: paths(&["listed/inner"]),
        permissions: paths(&["listed"]),
        ..Changes::default()
    };
    assert_eq!(told(&watch).await, expected);
    workspace.write("listed/inner/deep/file.txt", "");
    assert_told(&watch, &["listed/inner/deep/file.txt"]).await;
}

#[tokio::test]
async fn new_permissions_of_a_folder_are_told_apart_from_changes_in_it() {
    let workspace = Workspace::new();
    workspace.make_folder("src");
    let watch = workspace.watch().await;

    workspace.set_mode("src", 0o700);

    let expected = Changes {
        permissions: paths(&["src"]),
        ..Changes::default()
    };
    assert_eq!(told(&watch).await, expected);
}
