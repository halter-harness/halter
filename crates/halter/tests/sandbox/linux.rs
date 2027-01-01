//! What only the Linux sandbox does: a fresh bubblewrap sandbox per command, stopped from
//! inside, with its own processes, terminal session and capabilities.

use std::collections::BTreeSet;
use std::fs;
use std::future::pending;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use halter_core::sandbox::bubblewrap::Bubblewrap;
use halter_core::sandbox::file_rules::{FileRules, PolicyPaths, SessionPaths, WorkspaceAccess};
use halter_core::sandbox::hidden_paths::built_in_hidden;
use halter_core::sandbox::stand_in::{StandInLock, remove_left_stand_ins};
use halter_core::tool::shell::{Ending, Shell};
use nix::sys::stat::Mode;
use nix::unistd::mkfifo;

use crate::on_a_thread::on_a_thread;
use crate::support::{
    LIMIT, Scratch, check, clock, environment, exit_code, run, run_letting_time_pass, unwatched,
    without_and_with, write_program,
};

#[tokio::test]
async fn an_exit_code_over_128_is_not_taken_for_a_signal() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "exit 143").await;
    assert_eq!(run.ending, Ending::Exited(143));
}

#[tokio::test]
async fn a_death_by_signal_is_recorded_as_that_signal() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "kill -TERM $$").await;
    assert_eq!(run.ending, Ending::Signalled(15));
}

#[tokio::test]
async fn a_background_job_ends_with_its_command() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    // The job writes a file a moment after its command returns, which it never gets to do.
    run(&mut shell, "(sleep 0.3; touch late) > /dev/null 2>&1 &").await;
    let check = run(&mut shell, "sleep 0.6; test -e late").await;
    assert_ne!(exit_code(&check), 0);
}

#[tokio::test]
async fn a_server_and_its_client_work_in_one_command() {
    let scratch = Scratch::new();
    let command = "python3 -m http.server 8123 --bind 127.0.0.1 > /dev/null 2>&1 & \
        for _ in $(seq 50); do python3 -c 'import urllib.request; \
        print(urllib.request.urlopen(\"http://127.0.0.1:8123/\").status)' 2>/dev/null && break; \
        sleep 0.05; done";
    let run = run(&mut scratch.sandboxed(), command).await;
    assert!(run.output.contains("200"), "{}", run.output);
}

#[tokio::test]
async fn a_file_in_the_temporary_folder_is_there_for_the_next_command() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    run(&mut shell, "echo kept > /tmp/note").await;
    let run = run(&mut shell, "cat /tmp/note").await;
    assert_eq!(run.output, "exit code 0\nkept\n");
    assert!(scratch.path("temp/note").exists());
}

#[tokio::test]
async fn no_process_in_the_sandbox_shows_more_than_the_clean_environment() {
    let scratch = Scratch::new();
    let run = run(
        &mut scratch.sandboxed(),
        "for f in /proc/[0-9]*/environ; do tr '\\0' '\\n' 2>/dev/null < $f; done | cut -d= -f1 | sort -u",
    )
    .await;
    let names: Vec<&str> = run.output.lines().skip(1).collect();
    let allowed = [
        "GIT_TERMINAL_PROMPT",
        "HALTER_OUTPUTS",
        "HOME",
        "PATH",
        "OLDPWD",
        "PWD",
        "SHLVL",
        "_",
    ];
    assert!(names.contains(&"PATH"), "{names:?}");
    assert!(names.iter().all(|name| allowed.contains(name)), "{names:?}");
}

#[tokio::test]
async fn a_command_cannot_write_a_status_line_of_its_own() {
    let scratch = Scratch::new();
    // Writes a status into every file any process inside holds, then kills the halter binary
    // inside, its parent, so no real status follows.
    let run = run(
        &mut scratch.sandboxed(),
        "for f in /proc/[0-9]*/fd/*; do echo 'exited 0' > $f; done 2>/dev/null; kill -KILL $PPID",
    )
    .await;
    assert!(
        matches!(run.ending, Ending::Abandoned(_)),
        "{:?} {}",
        run.ending,
        run.output
    );
}

#[tokio::test]
async fn a_file_halter_inherited_open_does_not_reach_the_command() {
    let scratch = Scratch::new();
    let file = fs::File::open(scratch.path("work")).unwrap();
    // Not marked to close when a program starts, as a careless parent of Halter might leave
    // one.
    nix::fcntl::fcntl(
        &file,
        nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::empty()),
    )
    .unwrap();
    // The second command keeps bash from running `ls` in its own place.
    let run = run(&mut scratch.sandboxed(), "ls /proc/$$/fd; true").await;
    drop(file);
    let listed: Vec<&str> = run.output.lines().skip(1).collect();
    assert_eq!(listed, ["0", "1", "2"], "{}", run.output);
}

#[tokio::test]
async fn a_command_that_fills_bubblewraps_error_pipe_still_reports_its_end() {
    let scratch = Scratch::new();
    // A pipe holds 64 KiB, so the writer blocks until it is killed.
    let run = run(
        &mut scratch.sandboxed(),
        "head -c 70000 /dev/zero > /proc/1/fd/2 & exit 3",
    )
    .await;
    assert_eq!(run.ending, Ending::Exited(3), "{}", run.output);
}

#[tokio::test]
async fn a_job_left_behind_by_a_killed_sandbox_cannot_keep_a_protected_path() {
    let scratch = Scratch::new();
    let rules = scratch.rules_with_git_pointers();
    // The job keeps writing the pointer while the halter binary inside is killed, so the
    // sandbox's last processes are still running as bubblewrap exits.
    let run = run(
        &mut scratch.sandboxed_with(&rules),
        "(while :; do echo ../elsewhere > .git/commondir; done) 2>/dev/null & \
         until [ -s .git/commondir ]; do :; done; kill -KILL $PPID",
    )
    .await;
    assert!(
        matches!(run.ending, Ending::Abandoned(_)),
        "{:?}",
        run.ending
    );
    assert!(!scratch.path("work/.git/commondir").exists());
}

#[tokio::test]
async fn the_folder_of_the_machines_sockets_is_empty() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "ls -A /run").await;
    // The halter binary is the one thing bound there.
    assert_eq!(run.output, "exit code 0\nhalter\n");
}

#[tokio::test]
async fn the_command_holds_no_capability() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "grep CapEff /proc/self/status").await;
    assert!(run.output.contains("0000000000000000"), "{}", run.output);
    let run = run_as_check(&scratch, "id -u").await;
    assert_ne!(run.trim(), "0");
}

#[tokio::test]
async fn a_new_user_namespace_cannot_be_made() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "unshare --user true").await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn the_time_limit_stops_the_command_and_it_handles_the_polite_stop() {
    let scratch = Scratch::new();
    let template = "trap 'echo stopping; exit 9' TERM; READY; sleep 30 & wait";
    let waits = [crate::support::LIMIT_DURATION];
    let run = run_letting_time_pass(&scratch, template, &waits, Duration::from_secs(3)).await;
    assert_eq!(run.ending, Ending::TimedOut(LIMIT));
    assert!(run.output.contains("stopping"), "{}", run.output);
}

#[tokio::test]
async fn a_command_that_ignores_the_polite_stop_is_killed_after_the_grace() {
    let scratch = Scratch::new();
    let template = "trap '' TERM; READY; exec sleep 30";
    let waits = [crate::support::LIMIT_DURATION, Duration::from_secs(2)];
    // The program inside also kills after 2 seconds of real time, for when Halter has died.
    // Halter's own kill follows the test's clock, so the stop must come well before that.
    let run = run_letting_time_pass(&scratch, template, &waits, Duration::from_secs(1)).await;
    assert_eq!(run.ending, Ending::TimedOut(LIMIT));
}

#[tokio::test]
async fn a_sandbox_that_cannot_start_says_why() {
    let scratch = Scratch::new();
    let bubblewrap = Bubblewrap::new(
        PathBuf::from("/nonexistent/bwrap"),
        PathBuf::from(env!("CARGO_BIN_EXE_halter")),
        &scratch.rules(),
    );
    let mut shell = Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs());
    let run = run(&mut shell, "true").await;
    assert!(
        matches!(run.ending, Ending::CouldNotStart(_)),
        "{:?}",
        run.ending
    );
}

#[tokio::test]
async fn a_message_from_bubblewrap_is_the_reason_nothing_ran() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.temp = Path::new("/nonexistent/temp").to_owned();
    let run = run(&mut scratch.sandboxed_with(&rules), "true").await;
    match run.ending {
        Ending::CouldNotStart(message) => assert!(message.contains("bwrap"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_command_runs_in_a_terminal_session_of_its_own() {
    let scratch = Scratch::new();
    // The sixth field of the stat file is the session's id. Seen from inside the sandbox, a
    // session started outside it has the id 0.
    let session = run_as_check(&scratch, "read -r -a stat < /proc/$$/stat; echo ${stat[5]}").await;
    assert_ne!(session, "0");
}

#[test]
fn the_sandbox_ends_when_the_thread_that_started_it_ends() {
    let scratch = Scratch::new();
    let hold = scratch.path("work/hold");
    let made = std::process::Command::new("mkfifo")
        .arg(&hold)
        .status()
        .unwrap();
    assert!(made.success());
    let shell = scratch.sandboxed();
    // The reader learns when the command has the pipe open, and again when every writer has
    // closed it, which happens only when the command dies.
    let (opened, opened_here) = tokio::sync::oneshot::channel();
    let (closed, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut pipe = fs::File::open(hold).unwrap();
        let _ = opened.send(());
        let mut rest = Vec::new();
        let _ = std::io::Read::read_to_end(&mut pipe, &mut rest);
        let _ = closed.send(());
    });
    // The thread starts the command and ends without dropping the run, which would kill
    // bubblewrap by itself.
    let starter = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut shell = shell;
        let clock = clock();
        let run = shell.run(
            "exec 3> hold; exec sleep 30",
            1,
            LIMIT,
            &clock,
            pending(),
            unwatched(),
        );
        let mut run = Box::pin(run);
        runtime.block_on(async {
            tokio::select! {
                _ = &mut run => panic!("the command ended on its own"),
                _ = opened_here => {}
            }
        });
        std::mem::forget(run);
    });
    starter.join().unwrap();
    wait.recv_timeout(Duration::from_secs(3))
        .expect("the command should end once the thread that started it has ended");
}

#[tokio::test]
async fn a_sandbox_that_cannot_start_fails_the_start_up_check_with_the_fixes() {
    let scratch = Scratch::new();
    let rules = scratch.rules();
    let bubblewrap = Bubblewrap::new(
        PathBuf::from("/nonexistent/bwrap"),
        PathBuf::from(env!("CARGO_BIN_EXE_halter")),
        &rules,
    );
    let shell = Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs());
    let error = check(&scratch, shell, &rules).await.unwrap_err();
    assert!(error.to_string().contains("--sandbox outside"), "{error}");
}

async fn run_as_check(scratch: &Scratch, command: &str) -> String {
    let run = run(&mut scratch.sandboxed(), command).await;
    run.output.lines().nth(1).unwrap_or_default().to_owned()
}

#[tokio::test]
async fn a_command_cannot_point_git_at_settings_of_its_own() {
    let scratch = Scratch::new();
    let rules = scratch.rules_with_git_pointers();
    let run = run(
        &mut scratch.sandboxed_with(&rules),
        "echo ../elsewhere > .git/commondir; mkdir -p .git/modules/sub; echo done",
    )
    .await;
    assert!(run.output.contains("done"), "{}", run.output);
    assert!(!scratch.path("work/.git/commondir").exists());
    assert!(!scratch.path("work/.git/modules/sub").exists());
}

#[tokio::test]
async fn a_command_cannot_keep_a_git_pointer_by_locking_the_git_folder() {
    let scratch = Scratch::new();
    let rules = scratch.rules_with_git_pointers();
    let mut shell = scratch.sandboxed_with(&rules);
    for command in [
        "echo ../elsewhere > .git/commondir; chmod 555 .git",
        "echo ../elsewhere > .git/commondir; chmod 000 .git",
        "echo ../elsewhere > .git/commondir; chmod 600 .git",
        "mkdir -p .git/commondir/inner; chmod 555 .git",
    ] {
        let run = run(&mut shell, command).await;
        assert_eq!(run.ending, Ending::Exited(0), "{command}: {}", run.output);
        for left in ["commondir", "modules", "worktrees"] {
            let path = scratch.path("work/.git").join(left);
            assert!(fs::symlink_metadata(&path).is_err(), "{command}: {left}");
        }
    }
}

/// A shell for `rules` in a workspace that sessions share.
fn sharing(scratch: &Scratch, rules: &FileRules) -> Shell {
    let lock = StandInLock::new(&scratch.path("halter-home"), &rules.workspace);
    let bubblewrap = Bubblewrap::new(
        PathBuf::from("bwrap"),
        PathBuf::from(env!("CARGO_BIN_EXE_halter")),
        rules,
    )
    .sharing_the_workspace(lock);
    Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs())
}

#[tokio::test]
async fn sessions_that_overlap_leave_nothing_behind_in_the_git_folder() {
    let scratch = Scratch::new();
    let rules = scratch.rules_with_git_pointers();
    for pipe in ["work/started", "work/go-on", "work/second"] {
        mkfifo(&scratch.path(pipe), Mode::S_IRWXU | Mode::S_IRWXO).unwrap();
    }
    let mut first = sharing(&scratch, &rules);
    let mut second = sharing(&scratch, &rules);

    // The second starts while the first runs, and ends after it.
    let (first_run, second_run) = tokio::join!(
        async {
            let ran = run(&mut first, "echo > started; read -r _ < second").await;
            let go_on = scratch.path("work/go-on");
            on_a_thread(move || fs::write(go_on, "\n"))
                .await
                .unwrap()
                .unwrap();
            ran
        },
        async {
            let started = scratch.path("work/started");
            on_a_thread(move || fs::read(started))
                .await
                .unwrap()
                .unwrap();
            run(&mut second, "echo > second; read -r _ < go-on").await
        }
    );

    assert_eq!(first_run.ending, Ending::Exited(0), "{}", first_run.output);
    assert_eq!(
        second_run.ending,
        Ending::Exited(0),
        "{}",
        second_run.output
    );
    let left: BTreeSet<_> = fs::read_dir(scratch.path("work/.git"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["HEAD", "hooks"].map(Into::into).into());
}

#[tokio::test]
async fn a_command_of_one_session_does_not_open_a_missing_git_folder_to_anothers() {
    let scratch = Scratch::new();
    fs::remove_dir_all(scratch.path("work/.git")).unwrap();
    let rules = scratch.rules();
    for pipe in ["work/started", "work/go-on"] {
        mkfifo(&scratch.path(pipe), Mode::S_IRWXU | Mode::S_IRWXO).unwrap();
    }
    let started = scratch.path("work/started");
    let go_on = scratch.path("work/go-on");

    let mut first = sharing(&scratch, &rules);
    let waits = "echo > started; read -r _ < go-on; mkdir -p .git/hooks && echo made";
    let second = async {
        on_a_thread(move || fs::read(started))
            .await
            .unwrap()
            .unwrap();
        remove_left_stand_ins(&scratch.path("halter-home"), &rules.workspace);
        let ran = run(&mut sharing(&scratch, &rules), "echo ran").await;
        on_a_thread(move || fs::write(go_on, "\n"))
            .await
            .unwrap()
            .unwrap();
        ran
    };
    let (first, second) = tokio::join!(run(&mut first, waits), second);

    assert!(second.output.contains("ran"), "{}", second.output);
    assert_eq!(first.ending, Ending::Exited(1), "{}", first.output);
    assert!(!scratch.path("work/.git").exists());
}

#[tokio::test]
async fn no_command_runs_while_a_git_pointer_is_in_the_git_folder() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/.git/commondir"), "../elsewhere\n").unwrap();
    let rules = scratch.rules_with_git_pointers();
    let run = run(&mut scratch.sandboxed_with(&rules), "touch ran").await;
    assert!(
        matches!(&run.ending, Ending::CouldNotStart(why) if why.contains("commondir")),
        "{:?}",
        run.ending
    );
    assert!(!scratch.path("work/ran").exists());
}

#[tokio::test]
async fn a_git_file_runs_its_commands_and_cannot_be_changed() {
    let scratch = Scratch::new();
    fs::remove_dir_all(scratch.path("work/.git")).unwrap();
    fs::write(
        scratch.path("work/.git"),
        "gitdir: /no-such-repo/.git/worktrees/w\n",
    )
    .unwrap();
    let rules = scratch.rules_with_git_pointers();
    let mut shell = scratch.sandboxed_with(&rules);
    for _ in 0..2 {
        let run = run(
            &mut shell,
            "echo gitdir: ../evil > .git; mv .git moved; echo ok",
        )
        .await;
        assert!(run.output.ends_with("ok\n"), "{}", run.output);
        assert_eq!(run.ending, Ending::Exited(0), "{}", run.output);
    }
    let kept = fs::read_to_string(scratch.path("work/.git")).unwrap();
    assert!(kept.starts_with("gitdir: /no-such-repo"), "{kept}");
}

#[tokio::test]
async fn git_still_works_inside_the_sandbox() {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&work)
        .status()
        .unwrap();
    assert!(init.success());
    let rules = scratch.rules_with_git_pointers();
    let run = run(
        &mut scratch.sandboxed_with(&rules),
        "git -c safe.directory='*' -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false \
         commit -q --allow-empty -m first && git -c safe.directory='*' log --oneline | wc -l",
    )
    .await;
    assert_eq!(run.ending, Ending::Exited(0), "{}", run.output);
    assert!(run.output.ends_with("1\n"), "{}", run.output);
    assert!(!scratch.path("work/.git/commondir").exists());
}

#[tokio::test]
async fn git_adds_a_whole_project_that_has_no_settings_for_halter() {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&work)
        .status()
        .unwrap();
    assert!(init.success());
    let mut rules = scratch.rules_with_git_pointers();
    let settings = work.join(".halter");
    rules.protected.push(settings.clone());
    // A file that the user froze before there is one.
    rules.protected.push(settings.join("policy.toml"));
    let mut shell = scratch.sandboxed_with(&rules);
    let added = "echo new > new && git -c safe.directory='*' add -A && \
        git -c safe.directory='*' ls-files | grep -c -e '^new$' -e halter";
    let ran = run(&mut shell, added).await;
    assert_eq!(ran.ending, Ending::Exited(0), "{}", ran.output);
    assert!(ran.output.ends_with("1\n"), "{}", ran.output);
    // Nothing can be made there meanwhile, and nothing is left of it.
    let written = run(&mut shell, "echo x > .halter/policy.toml").await;
    assert_eq!(written.ending, Ending::Exited(1), "{}", written.output);
    assert!(!settings.exists());
}

/// Runs `command`, which must be refused because `folder` leads somewhere else.
async fn assert_refused(shell: &mut Shell, command: &str, folder: &str) {
    let refused = run(shell, command).await;
    let Ending::CouldNotStart(message) = refused.ending else {
        panic!("it ran: {:?}, {}", refused.ending, refused.output);
    };
    assert!(
        message.contains(&format!("{folder} now leads to")),
        "{message}"
    );
}

#[tokio::test]
async fn a_link_another_session_put_on_the_way_to_a_writable_folder_stops_commands_until_it_goes() {
    let scratch = Scratch::new();
    fs::remove_dir_all(scratch.path("work/.git")).unwrap();
    fs::create_dir_all(scratch.path("work/build/out")).unwrap();
    fs::create_dir(scratch.path("outside/out")).unwrap();
    let mut rules = scratch.rules();
    rules.writable = vec![scratch.path("work/build/out")];
    let mut shell = sharing(&scratch, &rules);
    let swap = run(
        &mut scratch.unsandboxed(),
        "mv build aside && ln -s ../outside build",
    )
    .await;
    assert_eq!(exit_code(&swap), 0, "{}", swap.output);

    assert_refused(&mut shell, "touch build/out/written", "build/out").await;

    assert!(!scratch.path("outside/out/written").exists());
    let back = run(&mut scratch.unsandboxed(), "rm build && mv aside build").await;
    assert_eq!(exit_code(&back), 0, "{}", back.output);
    let write = run(&mut shell, "touch build/out/written").await;
    assert_eq!(exit_code(&write), 0, "{}", write.output);
    // The refused command holds nothing back that would keep the empty file at `.git`.
    assert!(!scratch.path("work/.git").exists());
}

#[tokio::test]
async fn a_link_above_a_protected_or_hidden_path_stops_the_next_command() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.path("work/config/prod")).unwrap();
    fs::create_dir(scratch.path("outside/prod")).unwrap();
    let key = scratch.path("work/config/prod/key");
    let (mut protects, mut hides) = (scratch.rules(), scratch.rules());
    protects.protected.push(key.clone());
    hides.hidden.push(key);
    // Another session may write a workspace that is read-only in this one.
    let reads = FileRules {
        workspace_access: WorkspaceAccess::ReadOnly,
        ..hides.clone()
    };
    let mut shells = [&protects, &hides, &reads].map(|rules| scratch.sandboxed_with(rules));
    let swap = run(
        &mut scratch.unsandboxed(),
        "mv config aside && ln -s ../outside config",
    )
    .await;
    assert_eq!(exit_code(&swap), 0, "{}", swap.output);

    for shell in &mut shells {
        assert_refused(shell, "touch config/written", "work/config").await;
    }

    assert!(!scratch.path("outside/written").exists());
}

#[tokio::test]
async fn nothing_can_be_made_in_the_place_of_a_hidden_folder() {
    let scratch = Scratch::new();
    let keys = scratch.path("home/.ssh");
    let command = format!("cd '{}' && echo x > config", keys.display());
    let run = without_and_with(&scratch, &command).await;
    assert!(
        run.output.contains("Read-only file system"),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn a_socket_of_docker_or_a_key_agent_in_the_home_folder_cannot_be_reached() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.hidden = built_in_hidden(&scratch.path("home"));
    let mut shell = scratch.sandboxed_with(&rules);
    // Both ends name the socket from its folder, since the system takes no address over 107 bytes.
    let listen = |folder: &str, socket: &str| {
        let folder = scratch.path(folder);
        fs::create_dir_all(&folder).unwrap();
        let opened = fs::File::open(&folder).unwrap();
        let address = format!("/proc/self/fd/{}/{socket}", opened.as_raw_fd());
        let listener = UnixListener::bind(address).unwrap();
        // The sandbox maps root to another user, who may connect only where everyone may.
        fs::set_permissions(folder.join(socket), fs::Permissions::from_mode(0o777)).unwrap();
        let connect = format!(
            "cd '{}' && python3 -c 'import socket; \
             socket.socket(socket.AF_UNIX).connect(\"{socket}\")'",
            folder.display()
        );
        (listener, connect)
    };

    let (_other, connect) = listen("home/other", "s");
    let reached = run(&mut shell, &connect).await;
    assert_eq!(exit_code(&reached), 0, "{}", reached.output);

    for (folder, socket) in [
        ("home/.colima/default", "docker.sock"),
        ("home/.config/colima/default", "docker.sock"),
        ("home/.rd", "docker.sock"),
        ("home/.local/share/rancher-desktop/lima/0", "ssh.sock"),
        ("home/.1password", "agent.sock"),
        ("home", ".bitwarden-ssh-agent.sock"),
        ("home/snap/bitwarden/123", ".bitwarden-ssh-agent.sock"),
        (
            "home/.var/app/com.bitwarden.desktop/data",
            ".bitwarden-ssh-agent.sock",
        ),
    ] {
        let (_listener, connect) = listen(folder, socket);
        let refused = run(&mut shell, &connect).await;
        // A hidden folder is empty, and in the place of a hidden socket is an empty file.
        assert!(
            ["No such file or directory", "Connection refused"]
                .iter()
                .any(|failure| refused.output.contains(failure)),
            "{folder}: {}",
            refused.output
        );
    }
}

#[tokio::test]
async fn the_programs_beside_a_hidden_docker_socket_can_be_started() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.path("home/.rd/bin")).unwrap();
    write_program(
        &scratch.path("home/.rd/bin/helm"),
        "#!/bin/sh\necho helm ran\n",
    );
    fs::write(scratch.path("home/.rd/docker.sock"), "").unwrap();
    let paths = SessionPaths {
        pages: None,
        workspace: scratch.path("work"),
        temp: scratch.path("temp"),
        cache: scratch.path("outside/cache"),
        home: scratch.path("home"),
        halter_home: scratch.path("home/.halter"),
        sessions: scratch.path("home/.halter/sessions"),
        outputs: scratch.path("home/.halter/sessions/s1/outputs"),
        skills: None,
        profile: scratch.path("home/.halter/profile.toml"),
    };
    fs::create_dir(&paths.cache).unwrap();
    let rules =
        FileRules::for_session(&paths, &PolicyPaths::default(), WorkspaceAccess::Writable).unwrap();
    let command =
        "cd '{}' && bin/helm && ls".replace("{}", &scratch.path("home/.rd").display().to_string());

    let started = run(&mut scratch.sandboxed_with(&rules), &command).await;

    assert_eq!(started.output, "exit code 0\nhelm ran\nbin\n");
}

#[tokio::test]
async fn a_link_in_place_of_a_readable_folder_stops_the_next_command() {
    let scratch = Scratch::new();
    let programs = scratch.path("home/programs");
    fs::create_dir(&programs).unwrap();
    let mut rules = scratch.rules();
    rules.readable.push(programs.clone());
    let mut shell = scratch.sandboxed_with(&rules);
    fs::remove_dir(&programs).unwrap();
    std::os::unix::fs::symlink(".ssh", &programs).unwrap();

    let read = format!("cat '{}/id_test'", programs.display());
    assert_refused(&mut shell, &read, "home/programs").await;
}

#[tokio::test]
async fn a_hidden_folder_reached_through_an_absolute_link_is_empty_under_both_names() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    let keys = scratch.path("home/.ssh");
    std::os::unix::fs::symlink(&keys, scratch.path("home/keys")).unwrap();
    std::os::unix::fs::symlink(scratch.path("home"), scratch.path("other-home")).unwrap();
    rules.hidden = vec![
        keys,
        scratch.path("home/keys"),
        scratch.path("other-home/.ssh"),
    ];
    let mut shell = scratch.sandboxed_with(&rules);

    for path in &rules.hidden {
        let listed = run(&mut shell, &format!("ls -A '{}/'", path.display())).await;
        assert_eq!(
            listed.output,
            "exit code 0\n(no output)",
            "{}",
            path.display()
        );
    }
}

#[tokio::test]
async fn a_link_in_place_of_a_missing_folder_above_a_hidden_path_shows_no_hidden_folder() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("work/keys/prod.env"));
    let mut shell = scratch.sandboxed_with(&rules);
    let linked = run(&mut shell, "ln -s ../home/.ssh keys").await;
    assert_eq!(exit_code(&linked), 0, "{}", linked.output);

    assert_refused(&mut shell, "cat keys/id_test", "work/keys").await;
}

#[tokio::test]
async fn a_file_above_a_protected_or_hidden_path_stops_no_command() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/config"), "a file\n").unwrap();
    let mut rules = scratch.rules();
    rules
        .protected
        .push(scratch.path("work/config/prod/app.toml"));
    rules.hidden.push(scratch.path("work/config/prod/key"));

    let read = run(&mut scratch.sandboxed_with(&rules), "cat config").await;

    assert_eq!(exit_code(&read), 0, "{}", read.output);
    assert!(read.output.ends_with("a file\n"), "{}", read.output);
}

/// A stand-in for bubblewrap that runs the real one without the flags in `dropped` and with
/// those in `added`, as a broken or older sandbox would.
fn bubblewrap_changed(scratch: &Scratch, dropped: &str, added: &str) -> PathBuf {
    let script = scratch.path("bwrap-without");
    let real = ["/usr/bin/bwrap", "/bin/bwrap"]
        .into_iter()
        .find(|path| Path::new(path).exists())
        .expect("bubblewrap is installed");
    // The flags `--cap-drop`, `--uid` and `--gid` take a value, which goes with them.
    let text = format!(
        "#!/bin/bash\nargs=()\nskip=0\nfor a in \"$@\"; do\n\
         \x20 if [ $skip -gt 0 ]; then skip=0; continue; fi\n\
         \x20 case \" {dropped} \" in *\" $a \"*)\n\
         \x20   case $a in --cap-drop|--uid|--gid) skip=1;; esac; continue;; esac\n\
         \x20 args+=(\"$a\")\ndone\nexec {real} {added} \"${{args[@]}}\"\n"
    );
    fs::write(&script, text).expect("the scratch folder is writable");
    fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("the test owns the script");
    script
}

async fn check_with_bubblewrap(scratch: &Scratch, program: PathBuf) -> String {
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("home"));
    let bubblewrap = Bubblewrap::new(program, PathBuf::from(env!("CARGO_BIN_EXE_halter")), &rules);
    let shell = Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs());
    check(scratch, shell, &rules)
        .await
        .expect_err("the stand-in's sandbox must fail a check")
        .to_string()
}

#[tokio::test]
async fn a_sandbox_that_keeps_its_capabilities_fails_the_start_up_check() {
    let scratch = Scratch::new();
    // Run as a user and not root, bubblewrap drops every capability unless told to keep them.
    let program = bubblewrap_changed(&scratch, "--cap-drop --uid --gid", "--cap-add ALL");
    let error = check_with_bubblewrap(&scratch, program).await;
    assert!(error.contains("a command held a capability"), "{error}");
}

#[tokio::test]
async fn a_sandbox_that_lets_a_command_make_a_user_namespace_fails_the_start_up_check() {
    let scratch = Scratch::new();
    let program = bubblewrap_changed(&scratch, "--disable-userns", "");
    let error = check_with_bubblewrap(&scratch, program).await;
    assert!(error.contains("could make a user namespace"), "{error}");
}

#[tokio::test]
async fn a_sandbox_that_shares_the_network_fails_the_start_up_check() {
    let scratch = Scratch::new();
    let program = bubblewrap_changed(&scratch, "--unshare-net", "");
    let error = check_with_bubblewrap(&scratch, program).await;
    assert!(error.contains("connection"), "{error}");
}

#[tokio::test]
async fn a_sandbox_that_ends_without_a_status_is_reported_as_abandoned() {
    let scratch = Scratch::new();
    let silent = scratch.path("silent-bwrap");
    fs::write(&silent, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&silent, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let rules = scratch.rules();
    let bubblewrap = Bubblewrap::new(silent, PathBuf::from(env!("CARGO_BIN_EXE_halter")), &rules);
    let mut shell = Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs());
    let run = run(&mut shell, "true").await;
    assert!(
        matches!(run.ending, Ending::Abandoned(_)),
        "{:?}",
        run.ending
    );
}
