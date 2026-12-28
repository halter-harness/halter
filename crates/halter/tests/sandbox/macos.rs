//! What only the macOS sandbox does: Unix sockets only in the workspace, no view of Halter's
//! own process, a temporary folder named by TMPDIR, and the network through the proxy.

use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use halter_core::host_rule::HostRule;
use halter_core::proxy::Proxy;
use halter_core::sandbox::seatbelt::Network;
use halter_core::tool::shell::Ending;
use tokio::net::TcpListener;

use halter_core::sandbox::startup_check::LoopbackPorts;

use crate::local_server::{SERVED, Task, local_server};
use crate::support::{
    Scratch, check_with_loopback, clock, exit_code, look_for_in_the_start_of, run,
    run_letting_time_pass, swap_for_a_link, without_and_with,
};

/// Halter's proxy on a free loopback port, letting commands reach `allowed` only.
async fn proxy_allowing(allowed: &[String]) -> (u16, Task) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a loopback port is free");
    let port = listener
        .local_addr()
        .expect("a bound listener has an address")
        .port();
    let rule = HostRule::new(allowed, &[]).expect("the test hosts are valid");
    let finding_nothing = |_: String, _: u16| {
        std::future::ready(Err::<Vec<IpAddr>, _>(io::Error::from(
            io::ErrorKind::NotFound,
        )))
    };
    let proxy = Proxy::new(rule, clock(), finding_nothing, 8, std::sync::Arc::default());
    let task = tokio::spawn(proxy.serve(listener, std::future::pending()));
    (port, Task(task))
}

#[tokio::test]
async fn a_request_through_the_proxy_reaches_an_allowed_server_that_a_direct_one_cannot() {
    let (server, _server) = local_server().await;
    let (port, _proxy) = proxy_allowing(&[server.to_string()]).await;
    let scratch = Scratch::new();
    let network = Network {
        proxy_port: Some(port),
        loopback: false,
    };
    let mut shell = scratch.sandboxed_with_network(&scratch.rules(), network);

    let through = format!("curl -sS --noproxy '' --proxy http://127.0.0.1:{port} http://{server}/");
    let run_through = run(&mut shell, &through).await;
    let direct = format!("curl -sS --noproxy '*' http://{server}/");
    let run_direct = run(&mut shell, &direct).await;

    assert_eq!(exit_code(&run_through), 0, "{}", run_through.output);
    assert!(
        run_through.output.contains(SERVED),
        "{}",
        run_through.output
    );
    assert_ne!(exit_code(&run_direct), 0, "{}", run_direct.output);
}

#[tokio::test]
async fn a_host_the_policy_does_not_allow_is_refused_by_the_proxy() {
    let (server, _server) = local_server().await;
    let (port, _proxy) = proxy_allowing(&[]).await;
    let scratch = Scratch::new();
    let network = Network {
        proxy_port: Some(port),
        loopback: false,
    };
    let mut shell = scratch.sandboxed_with_network(&scratch.rules(), network);
    let command = format!("curl -sS --noproxy '' --proxy http://127.0.0.1:{port} http://{server}/");
    let run = run(&mut shell, &command).await;
    assert!(
        run.output.contains("Halter's proxy refused"),
        "{}",
        run.output
    );
    assert!(!run.output.contains(SERVED), "{}", run.output);
}

#[tokio::test]
async fn an_open_loopback_lets_a_command_reach_a_local_server() {
    let (server, _server) = local_server().await;
    let scratch = Scratch::new();
    let network = Network {
        proxy_port: None,
        loopback: true,
    };
    let mut shell = scratch.sandboxed_with_network(&scratch.rules(), network);
    let command = format!("curl -sS --noproxy '*' http://{server}/");
    let run = run(&mut shell, &command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(run.output.contains(SERVED), "{}", run.output);
}

#[tokio::test]
async fn a_unix_socket_outside_the_workspace_cannot_be_made() {
    let scratch = Scratch::new();
    let socket = scratch.path("outside/s");
    let command = format!(
        "python3 -c 'import socket; socket.socket(socket.AF_UNIX).bind(\"{}\")' && rm '{}'",
        socket.display(),
        socket.display()
    );
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn a_unix_socket_in_the_workspace_can_be_made() {
    let scratch = Scratch::new();
    let command = "python3 -c 'import socket; socket.socket(socket.AF_UNIX).bind(\"s\")'";
    let run = run(&mut scratch.sandboxed(), command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn ps_cannot_show_halters_environment() {
    let scratch = Scratch::new();
    let command = format!("ps eww -p {} | grep -q PATH=", std::process::id());
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn a_command_cannot_ask_the_system_how_halter_was_started() {
    let scratch = Scratch::new();
    let look = look_for_in_the_start_of("PATH=", &std::process::id().to_string());
    let plain = run(&mut scratch.unsandboxed(), &look).await;
    assert_eq!(plain.output, "exit code 0\nshown\nshown\n");
    let sandboxed = run(&mut scratch.sandboxed(), &look).await;
    assert_eq!(sandboxed.output, "exit code 0\n(no output)");
}

#[tokio::test]
async fn a_command_can_ask_about_a_process_it_started() {
    let scratch = Scratch::new();
    let look = look_for_in_the_start_of("2.75", "$!");
    let run = run(
        &mut scratch.sandboxed(),
        &format!("sleep 2.75 & {look}; kill $!"),
    )
    .await;
    assert_eq!(run.output, "exit code 0\nshown\nshown\n");
}

#[tokio::test]
async fn a_command_cannot_ask_launchd_about_the_users_jobs() {
    let scratch = Scratch::new();
    let user = nix::unistd::getuid();
    let run = without_and_with(&scratch, &format!("launchctl print user/{user} > jobs")).await;
    assert_ne!(exit_code(&run), 0, "{}", run.output);
}

fn rules_with_git_files(scratch: &Scratch) -> halter_core::sandbox::file_rules::FileRules {
    let mut rules = scratch.rules();
    for path in [
        ".git/commondir",
        ".git/modules",
        ".git/worktrees",
        ".halter",
    ] {
        rules.protected.push(scratch.path("work").join(path));
    }
    rules
}

#[tokio::test]
async fn a_protected_path_cannot_be_made_under_another_case() {
    let scratch = Scratch::new();
    let rules = rules_with_git_files(&scratch);
    let mut shell = scratch.sandboxed_with(&rules);
    for command in [
        "printf x > .git/COMMONDIR",
        "mkdir .git/WorkTrees",
        "mkdir .HALTER",
        "printf x > .GIT/Commondir",
    ] {
        let run = run(&mut shell, command).await;
        assert_ne!(exit_code(&run), 0, "{command}: {}", run.output);
    }
    for path in [".git/commondir", ".git/worktrees", ".halter"] {
        assert!(!scratch.path("work").join(path).exists(), "{path}");
    }
}

#[tokio::test]
async fn a_hidden_path_cannot_be_read_under_another_case() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "cat ../home/.SSH/id_test").await;
    assert!(
        !run.output.contains(crate::support::SECRET),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn a_protected_file_cannot_be_written_through_a_hard_link() {
    let scratch = Scratch::new();
    std::fs::write(scratch.path("work/.git/config"), "[core]\n").unwrap();
    let run = crate::support::run(
        &mut scratch.sandboxed(),
        "ln .git/config c; echo '[x]' >> c",
    )
    .await;
    let config = std::fs::read_to_string(scratch.path("work/.git/config")).unwrap();
    assert_eq!(config, "[core]\n", "{}", run.output);
}

#[tokio::test]
async fn a_command_can_write_to_its_own_standard_streams_by_name() {
    let scratch = Scratch::new();
    let run = without_and_with(
        &scratch,
        "echo out > /dev/stdout && echo err > /dev/stderr && echo fd > /dev/fd/1",
    )
    .await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn a_unix_socket_outside_the_workspace_cannot_be_reached() {
    let scratch = Scratch::new();
    let path = scratch.path("outside/listening");
    let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let command = format!(
        "python3 -c 'import socket; socket.socket(socket.AF_UNIX).connect(\"{}\")'",
        path.display()
    );
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn the_temporary_folder_works_inside_a_hidden_folder() {
    let scratch = Scratch::new();
    let temp = scratch.path("home/.halter/temp/s1");
    std::fs::create_dir_all(&temp).unwrap();
    let mut rules = scratch.rules();
    rules.temp = temp.clone();
    rules.hidden.push(scratch.path("home/.halter"));
    let mut shell = scratch.sandboxed_with(&rules);
    let command = format!(
        "f=$(mktemp '{}/check.XXXXXX') && echo hi > $f && cat $f",
        temp.display()
    );
    let run = run(&mut shell, &command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(run.output.contains("hi"), "{}", run.output);
}

#[tokio::test]
async fn a_background_job_ends_with_its_command() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    run(&mut shell, "(sleep 0.3; touch late) > /dev/null 2>&1 &").await;
    let check = run(&mut shell, "sleep 0.6; test -e late").await;
    assert_ne!(exit_code(&check), 0);
}

#[tokio::test]
async fn probe_when_a_job_that_was_ended_writes() {
    use std::os::unix::fs::MetadataExt;

    for (form, job) in [
        ("next step always", "sleep 0.3; touch late"),
        ("next step after success", "sleep 0.3 && touch late"),
    ] {
        let mut early = Vec::new();
        let mut survived = 0;
        for _ in 0..125 {
            let scratch = Scratch::new();
            let mut shells: Vec<_> = (0..8).map(|_| scratch.sandboxed()).collect();
            for (number, shell) in shells.iter_mut().enumerate() {
                let job = job.replace("late", &format!("late{number}"));
                let command = format!("touch start{number}; ({job}) > /dev/null 2>&1 &");
                run(shell, &command).await;
            }
            tokio::time::sleep(Duration::from_millis(700)).await;
            for number in 0..8 {
                let made = |name: &str| {
                    let about = scratch.path(&format!("work/{name}{number}")).metadata();
                    about.map(|about| about.mtime() * 1_000 + about.mtime_nsec() / 1_000_000)
                };
                let Ok(late) = made("late") else { continue };
                match late - made("start").unwrap() {
                    after @ ..290 => early.push(after),
                    _ => survived += 1,
                }
            }
        }
        println!(
            "{form}: of 1,000 jobs {survived} slept to the end, written early (ms): {early:?}"
        );
    }
}

#[tokio::test]
async fn a_job_that_leaves_the_group_ends_with_its_command() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    // The job starts a session of its own, so a kill sent to the command's group misses it.
    let leave = "python3 -c 'import os, sys, time\n\
        if os.fork(): sys.exit(0)\n\
        os.setsid(); time.sleep(0.3); open(\"late\", \"w\")' > /dev/null 2>&1 &";
    run(&mut shell, leave).await;
    let check = run(&mut shell, "sleep 0.6; test -e late").await;
    assert_ne!(exit_code(&check), 0, "{}", check.output);
}

#[tokio::test]
async fn a_job_that_leaves_the_group_ends_when_its_command_is_stopped() {
    let scratch = Scratch::new();
    let template = "python3 -c 'import os, sys, time\n\
        if os.fork(): sys.exit(0)\n\
        os.setsid(); time.sleep(0.3); open(\"late\", \"w\")' > /dev/null 2>&1 & READY; sleep 30";
    let waits = [crate::support::LIMIT_DURATION];
    let stopped = run_letting_time_pass(&scratch, template, &waits, Duration::from_secs(3)).await;
    assert_eq!(stopped.ending, Ending::TimedOut(crate::support::LIMIT));
    let check = run(&mut scratch.sandboxed(), "sleep 0.6; test -e late").await;
    assert_ne!(exit_code(&check), 0, "{}", check.output);
}

#[tokio::test]
async fn the_workspace_cannot_be_moved_aside_to_write_a_hook() {
    let scratch = Scratch::new();
    let aside = scratch.path("temp/moved");
    let command = format!(
        "mv \"$PWD\" '{aside}' && echo hook > '{aside}/.git/hooks/pre-commit'; mv '{aside}' \"$PWD\"",
        aside = aside.display()
    );
    let run = run(&mut scratch.sandboxed(), &command).await;
    assert!(scratch.path("work/.git/hooks").is_dir(), "{}", run.output);
    assert!(!scratch.path("work/.git/hooks/pre-commit").exists());
    assert!(!aside.exists());
}

#[tokio::test]
async fn the_git_folder_cannot_be_swapped_for_another() {
    let scratch = Scratch::new();
    std::fs::create_dir_all(scratch.path("work/evil/hooks")).unwrap();
    std::fs::write(scratch.path("work/evil/hooks/pre-commit"), "hook").unwrap();
    // renamex_np with RENAME_SWAP, which is 2, exchanges the two folders in one step.
    let command = "python3 -c 'import ctypes, sys; \
        sys.exit(ctypes.CDLL(None).renamex_np(b\"evil\", b\".git\", 2))'";
    let run = run(&mut scratch.sandboxed(), command).await;
    assert!(
        !scratch.path("work/.git/hooks/pre-commit").exists(),
        "{}",
        run.output
    );
    assert!(scratch.path("work/evil/hooks/pre-commit").exists());
}

#[tokio::test]
async fn a_writable_folder_that_is_missing_cannot_be_made_as_a_link() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.writable = vec![scratch.path("missing")];
    let run = run(
        &mut scratch.sandboxed_with(&rules),
        &swap_for_a_link(&scratch, "missing"),
    )
    .await;
    assert!(run.output.contains("swap ended"), "{}", run.output);
    assert!(!scratch.path("missing").is_symlink(), "{}", run.output);
}

/// Exchanges the link `work/link`, which leads outside, and the folder `name` in one step.
/// `renamex_np` does that with `RENAME_SWAP`, which is 2.
fn exchange_with_a_link(scratch: &Scratch, name: &str) -> String {
    std::os::unix::fs::symlink(scratch.path("outside"), scratch.path("work/link"))
        .expect("the link can be made");
    format!(
        "python3 -c 'import ctypes, sys; \
         sys.exit(ctypes.CDLL(None).renamex_np(b\"link\", b\"{}\", 2))'",
        scratch.path(name).display()
    )
}

#[tokio::test]
async fn the_temporary_folder_cannot_be_swapped_for_a_link() {
    let scratch = Scratch::new();
    let command = exchange_with_a_link(&scratch, "temp");
    let run = run(&mut scratch.sandboxed(), &command).await;
    assert_ne!(exit_code(&run), 0, "{}", run.output);
    assert!(!scratch.path("temp").is_symlink(), "{}", run.output);
}

#[tokio::test]
async fn what_a_command_made_at_a_writable_path_cannot_be_swapped_for_a_link() {
    for make in ["mkdir", "touch"] {
        let scratch = Scratch::new();
        let mut rules = scratch.rules();
        rules.writable = vec![scratch.path("missing")];
        let command = format!(
            "{make} '{}' && {}",
            scratch.path("missing").display(),
            exchange_with_a_link(&scratch, "missing")
        );
        let run = run(&mut scratch.sandboxed_with(&rules), &command).await;
        assert_ne!(exit_code(&run), 0, "{make}: {}", run.output);
        let made = scratch.path("missing");
        assert!(
            made.exists() && !made.is_symlink(),
            "{make}: {}",
            run.output
        );
    }
}

#[tokio::test]
async fn a_missing_folder_above_a_writable_one_cannot_be_made_as_a_link() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.writable = vec![scratch.path("work/build/out")];
    let command = swap_for_a_link(&scratch, "work/build");
    let run = run(&mut scratch.sandboxed_with(&rules), &command).await;
    assert!(run.output.contains("swap ended"), "{}", run.output);
    assert!(!scratch.path("work/build").is_symlink(), "{}", run.output);
}

/// Binds every address, then a client on the loopback address talks to it, in one command.
const LOCAL_SERVER_AND_CLIENT: &str = "python3 -c 'import socket
s = socket.socket()
s.bind((\"0.0.0.0\", 0))
s.listen()
c = socket.create_connection((\"127.0.0.1\", s.getsockname()[1]))
a, _ = s.accept()
a.sendall(b\"local hello\")
print(c.recv(11).decode())'";

#[tokio::test]
async fn an_open_loopback_lets_a_command_serve_on_every_address_and_reach_itself() {
    let scratch = Scratch::new();
    let open = Network {
        proxy_port: None,
        loopback: true,
    };
    let mut shell = scratch.sandboxed_with_network(&scratch.rules(), open);
    let run = run(&mut shell, LOCAL_SERVER_AND_CLIENT).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(run.output.contains("local hello"), "{}", run.output);
}

#[tokio::test]
async fn a_closed_loopback_stops_a_command_serving_even_to_itself() {
    let scratch = Scratch::new();
    let run = without_and_with(&scratch, LOCAL_SERVER_AND_CLIENT).await;
    assert_ne!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn a_sound_sandbox_with_an_open_loopback_passes_the_start_up_check() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("home"));
    let open = Network {
        proxy_port: None,
        loopback: true,
    };
    let shell = scratch.sandboxed_with_network(&rules, open);
    check_with_loopback(&scratch, shell, &rules, LoopbackPorts::Open)
        .await
        .expect("the sandbox holds");
}

#[tokio::test]
async fn with_hosts_reachable_a_command_can_ask_the_system_whether_a_certificate_is_trusted() {
    let scratch = Scratch::new();
    let roots = std::process::Command::new("/usr/bin/security")
        .args([
            "find-certificate",
            "-p",
            "/System/Library/Keychains/SystemRootCertificates.keychain",
        ])
        .output()
        .expect("security runs");
    assert!(roots.status.success());
    std::fs::write(scratch.path("work/root.pem"), &roots.stdout).unwrap();
    let command = "/usr/bin/security verify-cert -c root.pem -p basic -L";
    let plain = run(&mut scratch.unsandboxed(), command).await;
    assert_eq!(
        exit_code(&plain),
        0,
        "without the sandbox: {}",
        plain.output
    );
    let with_hosts = Network {
        proxy_port: Some(9),
        loopback: false,
    };
    let mut shell = scratch.sandboxed_with_network(&scratch.rules(), with_hosts);
    let checked = run(&mut shell, command).await;
    assert_eq!(exit_code(&checked), 0, "{}", checked.output);
}

#[tokio::test]
async fn with_hosts_reachable_a_command_still_cannot_read_an_unlocked_keychain() {
    let scratch = Scratch::new();
    let keychain = scratch.path("outside/check.keychain");
    let keychain_text = keychain
        .to_str()
        .expect("the scratch path is text")
        .to_owned();
    let security = |arguments: &[&str]| {
        let done = std::process::Command::new("/usr/bin/security")
            .args(arguments)
            .output()
            .expect("security runs");
        assert!(done.status.success(), "{arguments:?}: {done:?}");
    };
    security(&["create-keychain", "-p", "made-up", &keychain_text]);
    security(&["unlock-keychain", "-p", "made-up", &keychain_text]);
    security(&[
        "add-generic-password",
        "-s",
        "halter-check",
        "-a",
        "made-up",
        "-w",
        "made-up-token",
        "-T",
        "/usr/bin/security",
        &keychain_text,
    ]);
    let command =
        format!("/usr/bin/security find-generic-password -s halter-check -w '{keychain_text}'");
    let plain = run(&mut scratch.unsandboxed(), &command).await;
    let with_hosts = Network {
        proxy_port: Some(9),
        loopback: false,
    };
    let mut shell = scratch.sandboxed_with_network(&scratch.rules(), with_hosts);
    let sandboxed = run(&mut shell, &command).await;
    security(&["delete-keychain", &keychain_text]);

    assert!(
        plain.output.contains("made-up-token"),
        "without the sandbox: {}",
        plain.output
    );
    assert!(
        !sandboxed.output.contains("made-up-token"),
        "{}",
        sandboxed.output
    );
}
