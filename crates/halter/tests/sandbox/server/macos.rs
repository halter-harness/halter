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

#[tokio::test]
async fn zz_try_real_runtimes() {
    use std::process::Command;
    let sh = |line: &str| {
        let out = Command::new("bash").args(["-c", line]).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };
    eprintln!("{}", sh("for p in node python3 python3.13 python3.14; do for q in $(which -a $p); do echo \"== $q -> $(realpath $q)\"; otool -L $(realpath $q) | head -40; done; done; xcode-select -p; ls -l /var/db/xcode_select_link /var/select; ls /opt/homebrew/opt | head -100 | tr '\\n' ' '; ls -ld /opt/homebrew/Cellar/node*/*; ls -ld /usr/local /usr/local/bin /opt /opt/homebrew"));
    for (name, script, code) in [
        ("node", "s.js", "const os=require('os');console.error('NODE UP',process.version,os.tmpdir(),require('crypto').randomUUID());process.stdin.on('end',()=>{}).resume();"),
        ("python3", "s.py", "import sys,ssl,json,tempfile,uuid\nprint('PY UP',sys.version,tempfile.gettempdir(),file=sys.stderr)\n"),
    ] {
        for program in sh(&format!("which -a {name}")).lines() {
            let place = Place::new();
            fs::write(place.path(&format!("home/server/{script}")), code).unwrap();
            for read in [vec![], vec!["/opt/homebrew"], vec!["/Applications/Xcode.app/Contents/Developer"]] {
                let mut settings = place.settings();
                settings.command = vec![program.to_owned(), place.path(&format!("home/server/{script}")).display().to_string()];
                if read.first().is_some_and(|r| *r == "/opt/homebrew") {
                    settings.read = sh("for p in /opt/homebrew/opt/*; do realpath $p; done").lines().map(Into::into).filter(|p: &std::path::PathBuf| p.exists()).take(60).collect();
                } else {
                    settings.read = read.iter().map(Into::into).collect();
                }
                let settings2 = settings.clone();
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| place.sandbox(&settings2)));
                match made {
                    Ok(Ok(sandbox)) => {
                        match sandbox.start() {
                            Ok((running, pipes)) => {
                                drop(pipes);
                                let said = crate::support::within_3_seconds(running.end(&crate::support::clock())).await;
                                eprintln!("#### {program} read {read:?}: {said}");
                            }
                            Err(e) => eprintln!("#### {program} {read:?}: start {e}"),
                        }
                    }
                    Ok(Err(e)) => eprintln!("#### {program} {read:?}: sandbox {e}"),
                    Err(_) => eprintln!("#### {program} {read:?}: install"),
                }
            }
        }
    }
}
