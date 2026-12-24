//! What only the macOS sandbox of a server does. Its rules go by the names of paths.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use halter_core::policy::ServerWorkspace;

use super::{NOT_SEEN, NOT_WRITTEN, OBEYS, Place, Server, TOKEN, TOKEN_NAME, nothing_holds, shown};
use crate::support::{
    SECRET, clock, look_for_in_the_start_of, run, within_3_seconds, write_program,
};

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
async fn a_hidden_file_whose_folder_got_another_name_is_told_of() {
    let mut place = Place::new();
    fs::create_dir(place.path("work/config")).unwrap();
    let hidden = place.path("work/config/secret.env");
    fs::write(&hidden, SECRET).unwrap();
    place.policy.hidden = vec![hidden.clone()];
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Read;
    let server = place.start_in_workspace(&settings).await;
    assert_eq!(server.running.first_opened_path(), None);
    fs::rename(place.path("work/config"), place.path("work/config-old")).unwrap();
    assert_eq!(server.running.first_opened_path(), Some(hidden.as_path()));
    server.end().await;
}

#[tokio::test]
async fn a_server_that_kills_what_holds_it_is_ended_all_the_same() {
    let place = Place::new();
    let mut server = place.start(&place.settings());
    // The sleep pays no heed to the server's end, and the mode that would end it is gone. It holds
    // the output open for as long as it runs.
    server
        .does("trap '' HUP TERM; sleep 60 & kill -9 $PPID")
        .await;
    let Server {
        running,
        input,
        output,
    } = server;
    drop(input);
    within_3_seconds(running.end(&clock())).await;
    nothing_holds(output).await;
}

#[tokio::test]
async fn a_server_and_a_command_cannot_ask_how_the_other_or_halter_was_started() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.credentials = vec![TOKEN_NAME.to_owned()];
    let mut server = place.start(&settings);
    // The halter binary that started the server holds what the server was given.
    let holder = server.does("echo $PPID").await;
    let holder = holder.lines().next().expect("a process id");

    // Not the whole token, since another test looks for that on every command line of the machine.
    let look = look_for_in_the_start_of(&TOKEN[..TOKEN.len() - 1], holder);
    let plain = run(&mut place.scratch.unsandboxed(), &look).await;
    assert_eq!(plain.output, "exit code 0\nshown\nshown\n");
    let from_a_command = place.command(&look).await;
    assert_eq!(from_a_command, "exit code 0\n(no output)");

    let look = look_for_in_the_start_of("PATH=", &std::process::id().to_string());
    let plain = run(&mut place.scratch.unsandboxed(), &look).await;
    assert_eq!(plain.output, "exit code 0\nshown\nshown\n");
    assert_eq!(server.does(&look).await, "0");
    server.end().await;
}

#[tokio::test]
async fn a_server_looks_at_every_folder_on_the_way_to_a_system_file() {
    let place = Place::new();
    let mut server = place.start(&place.settings());
    for folder in ["/usr", "/private", "/private/etc", "/Library/Developer"] {
        let seen = server.does(&format!("stat -f %HT {folder}")).await;
        assert_eq!(seen, "Directory\n0", "{folder}");
    }
    server.end().await;
}

#[tokio::test]
async fn a_server_can_use_the_git_and_python_of_the_system() {
    let place = Place::new();
    let mut server = place.start(&place.settings());
    // GitHub's machines have chosen the tools in Xcode, which a server does not see. What finds the
    // tools also says each time that it can't keep a list of them in the user's own folder.
    for (tool, says) in [("git", "git version"), ("python3", "Python 3")] {
        let seen = server
            .does(&format!("/usr/bin/{tool} --version 2>/dev/null"))
            .await;
        assert!(seen.starts_with(says) && seen.ends_with("\n0"), "{seen}");
    }
    server.end().await;
}

#[tokio::test]
async fn a_file_named_by_the_second_name_of_its_disk_is_no_file_of_the_system() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.read = vec![format!("/System/Volumes/Data{}", place.path("home").display()).into()];
    // The system may lead it back to its usual name, which would show it.
    let real = settings.read[0].canonicalize().unwrap();
    let is_usual = !real.starts_with("/System/Volumes");
    assert_eq!(
        place.sandbox(&settings).is_ok(),
        is_usual,
        "{}",
        real.display()
    );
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

/// A server that says what its two libraries say.
const LINKED: &str = r#"
#include <stdio.h>
const char *near(void);
const char *far(void);
int main(void) {
    char line[64];
    while (fgets(line, sizeof line, stdin)) {
        printf("%s %s\nend of answer\n", near(), far());
        fflush(stdout);
    }
    return 0;
}
"#;

/// Compiles `code` to the file at `made` for this Mac.
fn compile(code: &str, made: &Path, options: &[&str]) {
    let source = made.with_extension("c");
    fs::write(&source, code).expect("the scratch folder is writable");
    let compiler = Command::new("/usr/bin/cc")
        .arg(&source)
        .arg("-o")
        .arg(made)
        .args(options)
        .output()
        .expect("a Mac that built this has a compiler");
    let said = String::from_utf8_lossy(&compiler.stderr);
    assert!(compiler.status.success(), "{said}");
}

#[tokio::test]
async fn a_compiled_server_starts_with_the_libraries_it_loads_from_folders_of_the_user() {
    let place = Place::new();
    // As Homebrew lays them out: each version in a folder of its own, and a link to it.
    for folder in [
        "home/app/bin",
        "home/app/lib",
        "home/Cellar/far/1/lib",
        "home/opt",
    ] {
        fs::create_dir_all(place.path(folder)).unwrap();
    }
    symlink("../Cellar/far/1", place.path("home/opt/far")).unwrap();
    let near = place.path("home/app/lib/libnear.dylib");
    let code = "const char *near(void) { return \"near\"; }";
    compile(
        code,
        &near,
        &["-dynamiclib", "-install_name", "@rpath/libnear.dylib"],
    );
    let far = place.path("home/opt/far/lib/libfar.dylib");
    let far = far.to_str().unwrap();
    let real = place.path("home/Cellar/far/1/lib/libfar.dylib");
    let code = "const char *far(void) { return \"far\"; }";
    compile(code, &real, &["-dynamiclib", "-install_name", far]);
    let serve = place.path("home/app/bin/serve");
    let near = near.to_str().unwrap();
    compile(
        LINKED,
        &serve,
        &[near, far, "-Wl,-rpath,@loader_path/../lib"],
    );
    let link = place.path("home/serve");
    symlink("app/bin/serve", &link).unwrap();

    let mut settings = place.settings();
    settings.command = vec![link.display().to_string()];
    let mut server = place.start(&settings);
    assert_eq!(server.does("").await, "near far");
    server.end().await;
}

#[tokio::test]
async fn only_a_compiled_server_with_a_host_asks_the_system_about_a_certificate() {
    let place = Place::new();
    let roots = Command::new("/usr/bin/security")
        .args([
            "find-certificate",
            "-p",
            "/System/Library/Keychains/SystemRootCertificates.keychain",
        ])
        .output()
        .unwrap();
    assert!(roots.status.success());
    let root = place.path("home/root.pem");
    fs::write(&root, &roots.stdout).unwrap();
    // What counts is the name of the program that runs the script.
    symlink("/bin/bash", place.path("home/server/python3")).unwrap();
    let python = place.path("home/server/python3").display().to_string();
    let in_python = place.path("home/server/serve-in-python");
    write_program(&in_python, &OBEYS.replace("/bin/bash", &python));

    let mut compiled = place.settings();
    compiled.read = vec![root.clone()];
    let without_hosts = compiled.clone();
    compiled.hosts = vec!["example.com:443".to_owned()];
    let mut scripted = compiled.clone();
    scripted.command = vec![in_python.display().to_string()];

    let check = format!(
        "/usr/bin/security verify-cert -c {} -p basic -L",
        shown(&root)
    );
    for (settings, is_answered) in [(compiled, true), (scripted, false), (without_hosts, false)] {
        let mut server = place.start(&settings);
        let said = server.does(&check).await;
        assert_eq!(said.ends_with("\n0"), is_answered, "{settings:?}: {said}");
        server.end().await;
    }
}
