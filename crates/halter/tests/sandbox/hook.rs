//! What the sandbox of a hook lets it do, and how each way it can end is told.

use std::fs;
use std::future::{pending, ready};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use halter_core::extension_install::ExtensionInstall;
use halter_core::extensions::{HookEnding, HookTime};
use halter_core::hook::HookRun;
use halter_core::policy::{HookSettings, ProjectExtensions};
use halter_core::sandbox::running_program::ProgramSandbox;
#[cfg(target_os = "linux")]
use halter_core::sandbox::session_sandbox::SandboxProgram;

use crate::server::{NOT_SEEN, NOT_WRITTEN, Place, in_its_own_session};
use crate::support::{clock, within_3_seconds, write_program};

const LIMIT: Duration = Duration::from_secs(10);

/// A hook that is this bash `script`, in the made-up home folder.
pub(crate) fn hook(place: &Place, when: HookTime, script: &str) -> ProgramSandbox {
    let program = place.path("home/server/hook");
    write_program(&program, &format!("#!/bin/bash\n{script}\n"));
    let settings = HookSettings {
        when,
        tools: vec!["shell".to_owned()],
        command: vec![program.display().to_string(), "--strict".to_owned()],
        read: Vec::new(),
        time_limit: LIMIT,
        enabled: true,
    };
    let session = place.session(&place.search_path());
    let search_path = session.hook_search_path(&place.search_path(), &place.policy);
    let install = ExtensionInstall::read(&settings.command, &settings.read, &search_path)
        .expect("the install can be read");
    session
        .for_hook(&settings, &install, &place.policy, place.environment())
        .expect("the sandbox can be made")
}

/// Runs a hook before a call until it ends by itself.
async fn run(place: &Place, script: &str, input: &str) -> HookRun {
    let sandbox = hook(place, HookTime::BeforeCall, script);
    within_3_seconds(sandbox.run_once(input, LIMIT, pending(), &clock())).await
}

fn exited(code: i32, errors: &str) -> HookRun {
    HookRun {
        errors: errors.to_owned(),
        ..HookRun::silent(HookEnding::Exited { code })
    }
}

#[tokio::test]
async fn a_hook_reads_the_call_and_answers_by_its_exit_status() {
    let place = Place::new();
    let script = "read -r call\n\
        [[ $call != *'npm publish'* ]] || { echo 'ask before you publish' >&2; exit 2; }\n\
        [ \"$1\" = --strict ] || exit 3";
    let run = |input: &'static str| run(&place, script, input);
    assert_eq!(run("{\"command\":\"npm test\"}\n").await, exited(0, ""));
    assert_eq!(
        run("{\"command\":\"npm publish\"}\n").await,
        exited(2, "ask before you publish")
    );
    // Its folder for temporary files is gone, and so it is for the next run.
    assert!(!place.path("home/.halter/temp/s1.hook").exists());
}

#[tokio::test]
async fn a_hook_that_leaves_its_input_and_writes_a_lot_still_ends() {
    let place = Place::new();
    let input = "x".repeat(300_000);
    let script = "exec <&-; yes 'a line' | head -c 300000; exit 4";
    let run = run(&place, script, &input).await;
    assert_eq!(run.ending, HookEnding::Exited { code: 4 });
    // Every byte was read, whether it is kept or not.
    assert_eq!(run.left_out, 300_000 - 2048);
}

#[tokio::test]
async fn a_hook_that_a_signal_ends_is_told_apart_from_one_that_exits() {
    let place = Place::new();
    let signalled = |signal| HookEnding::Signalled { signal };
    assert_eq!(run(&place, "kill -SEGV $$", "").await.ending, signalled(11));
    assert_eq!(run(&place, "exit 139", "").await, exited(139, ""));
    // This kills what started the hook inside too, so nothing says how the hook ended.
    let all = "kill -KILL -- -1; kill -KILL $PPID; sleep 60";
    let ending = run(&place, all, "").await.ending;
    assert_eq!(ending, signalled(9));
}

#[tokio::test]
async fn a_hook_whose_program_is_gone_is_not_started() {
    let place = Place::new();
    let sandbox = hook(&place, HookTime::BeforeCall, "exit 0");
    write_program(&place.path("home/server/hook"), "#!/no/such/shell\n");
    let run = within_3_seconds(sandbox.run_once("", LIMIT, pending(), &clock())).await;
    let HookEnding::NotStarted { reason } = &run.ending else {
        panic!("{run:?}");
    };
    assert!(reason.contains("cannot start"), "{reason}");
}

/// A program in place of bubblewrap fails here before anything of Halter's runs.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_hook_whose_sandbox_cannot_be_made_is_not_started_and_says_why() {
    for (script, why) in [
        ("echo 'no permission' >&2; exit 1", "no permission"),
        ("exit 1", "the sandbox ended before it"),
    ] {
        let mut place = Place::new();
        let SandboxProgram::Bubblewrap { program, .. } = &mut place.program else {
            panic!("Linux has bubblewrap");
        };
        *program = place.scratch.path("home/bwrap");
        write_program(program, &format!("#!/bin/sh\n{script}\n"));
        let sandbox = hook(&place, HookTime::BeforeCall, "exit 0");
        let run = within_3_seconds(sandbox.run_once("", LIMIT, pending(), &clock())).await;
        let reason = why.to_owned();
        assert_eq!(run.ending, HookEnding::NotStarted { reason }, "{run:?}");
    }
}

#[test]
fn the_folder_that_only_the_hooks_here_go_without_is_found_in_the_path() {
    let mut place = Place::new();
    let environment = place.path("work/.venv");
    let of_the_blog = place.path("home/blog/bin");
    for folder in [
        &environment.join("bin"),
        &of_the_blog,
        &place.path("work/bin"),
    ] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(environment.join("pyvenv.cfg"), "").unwrap();
    place.policy.extensions.projects.push(ProjectExtensions {
        folder: place.path("home/blog"),
        hooks: Vec::new(),
        on: Vec::new(),
        off: Vec::new(),
        writable: Vec::new(),
    });
    // Every hook goes without the second and the third, wherever it runs.
    let everywhere = ["/usr/bin".into(), environment.join("bin"), of_the_blog];
    let session = place.session(&place.search_path());
    let hidden = |folders: &[PathBuf]| {
        let search_path = std::env::join_paths(folders).unwrap();
        session.hidden_from_hooks_here(&search_path, &place.policy)
    };

    assert_eq!(hidden(&everywhere), None);
    let with_one_more = [&everywhere[..], &[place.path("work/bin")]].concat();
    assert_eq!(hidden(&with_one_more), Some(place.path("work/bin")));
}

/// Both a hook that is out of time and one that is stopped end with all they started.
#[tokio::test]
async fn a_hook_is_stopped_at_its_time_limit_and_when_it_is_asked_to() {
    let place = Place::new();
    let script = format!(
        "trap '' TERM HUP; {} & echo here >&2; while :; do sleep 60; done",
        in_its_own_session("sleep 60")
    );
    let sandbox = hook(&place, HookTime::BeforeCall, &script);
    let time = clock();
    let (run, ()) = within_3_seconds(async {
        tokio::join!(
            sandbox.run_once("", LIMIT, pending(), &time),
            time.advance_through_sleep(LIMIT)
        )
    })
    .await;
    assert_eq!(run.ending, HookEnding::TimedOut);
    let stopped = sandbox.run_once("", LIMIT, ready(()), &time);
    let run = within_3_seconds(stopped).await;
    assert_eq!(run.ending, HookEnding::Cancelled);
}

#[tokio::test]
async fn what_a_hook_wrote_before_it_was_stopped_is_told() {
    let place = Place::new();
    let begun = place.path("work/begun");
    let script = format!("echo here >&2; touch {}; sleep 60", begun.display());
    let sandbox = hook(&place, HookTime::AfterCall, &script);
    let time = clock();
    let stop = async {
        while !begun.exists() {
            tokio::task::yield_now().await;
        }
    };
    let stopped = within_3_seconds(sandbox.run_once("", LIMIT, stop, &time)).await;
    assert_eq!(
        stopped,
        HookRun {
            errors: "here".to_owned(),
            ..HookRun::silent(HookEnding::Cancelled)
        }
    );
}

#[tokio::test]
async fn a_hook_before_a_call_reads_the_workspace_and_changes_nothing() {
    let place = Place::new();
    let notes = place.path("work/notes.txt");
    let script = format!(
        "cat {0} >&2; echo more >> {0}; ls {1} >&2; env >&2",
        notes.display(),
        place.path("home/diary.txt").display()
    );
    let said = run(&place, &script, "").await.errors;
    assert!(said.starts_with("the project's own\n"), "{said}");
    assert!(said.contains(NOT_WRITTEN), "{said}");
    assert!(said.contains(NOT_SEEN), "{said}");
    assert!(!said.contains("made-up"), "{said}");
    assert!(!said.contains("work/bin"), "{said}");
    assert_eq!(fs::read_to_string(notes).unwrap(), "the project's own\n");
}

#[tokio::test]
async fn a_hook_after_a_call_may_change_the_workspace_and_no_protected_file() {
    let place = Place::new();
    let work = place.path("work");
    let script = format!(
        "cd {} && echo tidy > notes.txt; echo evil > .git/config; [ ! -s .git/config ]",
        work.display()
    );
    let sandbox = hook(&place, HookTime::AfterCall, &script);
    let run = within_3_seconds(sandbox.run_once("", LIMIT, pending(), &clock())).await;
    assert_eq!(run.ending, HookEnding::Exited { code: 0 }, "{run:?}");
    assert_eq!(
        fs::read_to_string(work.join("notes.txt")).unwrap(),
        "tidy\n"
    );
}

/// A command may write such a workspace too, and a hook runs no longer than one.
#[tokio::test]
async fn a_hook_after_a_call_may_change_a_workspace_that_has_no_repository_but_not_make_one() {
    let place = Place::new();
    let work = place.path("work");
    fs::remove_dir_all(work.join(".git")).unwrap();
    let script = format!(
        "cd {} && echo tidy > notes.txt && ! mkdir .git && ! touch .git/config",
        work.display()
    );
    let sandbox = hook(&place, HookTime::AfterCall, &script);
    let run = within_3_seconds(sandbox.run_once("", LIMIT, pending(), &clock())).await;
    assert_eq!(run.ending, HookEnding::Exited { code: 0 }, "{run:?}");
    assert_eq!(
        fs::read_to_string(work.join("notes.txt")).unwrap(),
        "tidy\n"
    );
    assert!(!work.join(".git").exists());
}

/// Git would take the settings and hooks of such a workspace for its own.
#[tokio::test]
async fn no_hook_starts_in_a_workspace_that_looks_like_a_bare_repository() {
    let place = Place::new();
    fs::write(place.path("work/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::create_dir(place.path("work/objects")).unwrap();
    let sandbox = hook(&place, HookTime::AfterCall, "exit 0");
    let run = within_3_seconds(sandbox.run_once("", LIMIT, pending(), &clock())).await;
    let HookEnding::NotStarted { reason } = &run.ending else {
        panic!("{run:?}");
    };
    assert!(reason.contains("bare Git repository"), "{reason}");
}

#[tokio::test]
async fn the_start_of_what_a_hook_writes_is_kept() {
    let place = Place::new();
    let short = run(&place, "echo; echo '  Formatted a.py.'; echo", "").await;
    assert_eq!(
        (short.output.as_str(), short.left_out),
        ("Formatted a.py.", 0)
    );
    // A model's provider refuses a request that holds a NUL byte.
    let nul = run(&place, r"printf 'a\0b'; printf 'c\0d' >&2; exit 1", "").await;
    assert_eq!(
        (nul.output.as_str(), nul.errors.as_str()),
        ("a\u{fffd}b", "c\u{fffd}d")
    );
    let long = run(
        &place,
        "printf 'start'; yes é | tr -d '\\n' | head -c 6000",
        "",
    )
    .await;
    assert_eq!(long.output.len(), 2047, "{long:?}");
    assert!(long.output.starts_with("starté"), "{long:?}");
    assert!(long.output.ends_with('é'), "{long:?}");
    assert_eq!(long.left_out, 3958);
}

#[tokio::test]
async fn a_hook_reaches_no_network() {
    let place = Place::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let connect = format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
    let outside = Command::new("bash").args(["-c", &connect]).status();
    assert!(outside.unwrap().success());
    let run = run(
        &place,
        &format!("({connect}) && exit 5; env | grep -i proxy; [ $? = 1 ]"),
        "",
    )
    .await;
    assert_eq!(run.ending, HookEnding::Exited { code: 0 }, "{run:?}");
}
