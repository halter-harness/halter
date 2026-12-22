//! The checkpoint store's own sandbox: what git can reach there, and how a job on the store
//! starts, fails and ends.

use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};

use halter_core::checkpoint_store::StoreError;
use halter_core::checkpoint_store::git_program::{find_git, usable_version};
use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::snapshot::SnapshotProgress;
use halter_core::checkpoint_store::sorting::SnapshotLimits;
use halter_core::checkpoint_store::store_folder::make_store_folder;
use halter_core::checkpoint_store::store_jobs::{
    LONG_SNAPSHOT_LIMIT, OPEN_LIMIT, SNAPSHOT_LIMIT, StoreJobs, StorePlace,
};
use halter_core::checkpoints::CheckpointFailure;
#[cfg(target_os = "linux")]
use halter_core::sandbox::bubblewrap::Bubblewrap;
use halter_core::sandbox::file_rules::FileRules;
#[cfg(target_os = "macos")]
use halter_core::sandbox::seatbelt::{Network, Seatbelt};

use crate::support::{
    Scratch, clock, exit_code, program_without_modes, run, within_3_seconds, write_program,
};

/// A store's folder inside the hidden home folder, as in a real session.
fn store(scratch: &Scratch) -> PathBuf {
    let store = scratch.path("home/.halter/checkpoints/work-1");
    make_store_folder(&store).expect("the scratch folder is writable");
    store
}

/// The session's rules, with Halter's home hidden.
fn rules(scratch: &Scratch) -> FileRules {
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("home/.halter"));
    rules
}

#[cfg(target_os = "linux")]
fn sandboxed(rules: &FileRules, entry: &Path) -> StorePlace {
    StorePlace::Bubblewrap(Bubblewrap::new("bwrap".into(), entry.to_owned(), rules))
}

#[cfg(target_os = "macos")]
fn sandboxed(rules: &FileRules, entry: &Path) -> StorePlace {
    StorePlace::Seatbelt(Seatbelt::new(rules, entry, Network::NONE))
}

/// The jobs on this project's store with the git at `git`, first in the sandbox and then
/// outside it, run by the program at `entry`.
fn both_places(scratch: &Scratch, git: &Path, entry: &Path) -> [StoreJobs; 2] {
    let store = store(scratch);
    let rules = rules(scratch).for_checkpoint_store(&store);
    [
        sandboxed(&rules, entry),
        StorePlace::Outside(entry.to_owned()),
    ]
    .map(|place| {
        StoreJobs::new(
            place,
            StorePaths {
                git: git.to_owned(),
                store: store.clone(),
                workspace: scratch.path("work"),
            },
        )
    })
}

/// What was written to `pipe`, a named pipe, once every program that had it open is gone.
fn all_written_to(pipe: &Path) -> impl Future<Output = Vec<u8>> {
    let pipe = pipe.to_owned();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    // A thread of its own, since the test's end would wait for one of the runtime's. When
    // nothing ever opens the pipe, the test fails instead of hanging.
    std::thread::spawn(move || sender.send(fs::read(pipe)));
    async {
        let read = receiver.await.expect("the thread sends what it read");
        read.expect("the named pipe can be read")
    }
}

fn halter() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_halter"))
}

#[tokio::test]
async fn git_can_write_the_store_and_nothing_else() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    fs::write(scratch.path("work/a.txt"), "a").unwrap();
    fs::write(scratch.path("home/.halter/other"), "x").unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let work = scratch.path("work").display().to_string();
    let outside = scratch.path("outside").display().to_string();
    let key = scratch.path("home/.ssh/id_test").display().to_string();
    let other = scratch.path("home/.halter/other").display().to_string();
    let refused = [
        format!("echo x > {work}/new"),
        format!("echo x > {work}/a.txt"),
        format!("rm {work}/a.txt"),
        format!("mkdir -p {work}/.git/hooks/new"),
        format!("echo x > {outside}/new"),
        format!("grep . {key}"),
        format!("grep . {other}"),
        format!("exec 3<>/dev/tcp/127.0.0.1/{port}"),
    ];
    let allowed = [
        format!("cat {work}/a.txt"),
        format!("echo x > {}/new", store.display()),
    ];

    let rules = rules(&scratch).for_checkpoint_store(&store);
    let mut shell = scratch.sandboxed_with(&rules);
    for command in &allowed {
        let ran = run(&mut shell, command).await;
        assert_eq!(exit_code(&ran), 0, "{command}: {}", ran.output);
    }
    for command in &refused {
        let ran = run(&mut shell, command).await;
        assert_ne!(exit_code(&ran), 0, "{command}: {}", ran.output);
    }
    assert!(store.join("new").exists());
    // The same commands work where nothing stops them.
    let mut plain = scratch.unsandboxed();
    for command in &refused {
        let ran = run(&mut plain, command).await;
        assert_eq!(exit_code(&ran), 0, "{command}: {}", ran.output);
    }
}

#[tokio::test]
async fn a_store_is_opened_the_same_in_the_sandbox_and_outside_it() {
    let git = find_git().unwrap();
    let version = usable_version(&git).unwrap();
    for number in [0, 1] {
        let scratch = Scratch::new();
        // Neither stops a job: its git is told which folder is the store.
        fs::write(scratch.path("work/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir(scratch.path("work/objects")).unwrap();
        fs::write(scratch.path("work/.git/commondir"), "..\n").unwrap();
        let jobs = &both_places(&scratch, &git, halter())[number];
        for _ in 0..2 {
            let opened = within_3_seconds(jobs.open(&clock())).await;
            assert_eq!(opened, Ok(version.clone()));
        }
        assert!(store(&scratch).join("info/attributes").exists());
    }
}

#[tokio::test]
async fn a_git_that_is_too_old_is_reported_from_either_place() {
    let scratch = Scratch::new();
    let git = scratch.path("outside/git");
    write_program(&git, "#!/bin/sh\necho git version 2.30.0\n");
    for jobs in both_places(&scratch, &git, halter()) {
        let opened = within_3_seconds(jobs.open(&clock())).await;
        assert!(
            matches!(&opened, Err(StoreError::GitTooOld { found, .. }) if found == "2.30.0"),
            "{opened:?}"
        );
    }
    assert!(!store(&scratch).join("HEAD").exists());
}

#[tokio::test]
async fn a_job_that_gives_no_answer_says_why() {
    let scratch = Scratch::new();
    let git = find_git().unwrap();
    let program = program_without_modes(&scratch);
    for jobs in both_places(&scratch, &git, &program) {
        let error = within_3_seconds(jobs.open(&clock())).await.unwrap_err();
        let error = error.to_string();
        assert!(error.contains("cannot be opened"), "{error}");
        assert!(error.ends_with("no mode snapshot-entry"), "{error}");
    }
}

#[tokio::test]
async fn a_job_past_its_time_limit_is_stopped() {
    let scratch = Scratch::new();
    let git = scratch.path("outside/git");
    // A git that says it has started and then never ends.
    let ready = store(&scratch).join("ready");
    let script = format!("#!/bin/sh\necho x > {}\nexec sleep 60\n", ready.display());
    let made = std::process::Command::new("mkfifo").arg(&ready).status();
    assert!(made.unwrap().success());
    write_program(&git, &script);
    for jobs in both_places(&scratch, &git, halter()) {
        let clock = clock();
        let opening = jobs.open(&clock);
        let pass_time = async {
            all_written_to(&ready).await;
            clock.advance_through_sleep(OPEN_LIMIT).await;
        };
        let (opened, ()) = within_3_seconds(async { tokio::join!(opening, pass_time) }).await;
        let error = opened.unwrap_err().to_string();
        assert!(error.contains("longer than 30 seconds"), "{error}");
    }
}

#[tokio::test]
async fn what_a_job_that_died_had_started_is_stopped_too() {
    let scratch = Scratch::new();
    let held = store(&scratch).join("held");
    let made = std::process::Command::new("mkfifo").arg(&held).status();
    assert!(made.unwrap().success());
    // It leaves a child behind that has the named pipe open for as long as it runs. The pipe is
    // open before the child starts, so a child that is stopped at once has had it open too.
    let program = scratch.path("outside/dies");
    let held_name = held.display();
    write_program(
        &program,
        &format!(
            "#!/bin/sh\nexec 3>'{held_name}'\nsleep 60 </dev/null >/dev/null 2>&1 &\nkill -KILL $$\n"
        ),
    );
    for jobs in both_places(&scratch, &find_git().unwrap(), &program) {
        let last_one_gone = all_written_to(&held);
        let opening = async { jobs.open(&clock()).await };
        let (opened, gone) = within_3_seconds(async { tokio::join!(opening, last_one_gone) }).await;
        assert!(opened.is_err());
        assert_eq!(gone, b"");
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_workspace_below_the_real_temporary_folder_leaves_nothing_among_the_stores_files() {
    let scratch = Scratch::new();
    let name = format!("halter-store-test-{}", std::process::id());
    let work = Path::new("/tmp").join(&name);
    fs::create_dir_all(&work).unwrap();
    let store = store(&scratch);
    let mut rules = rules(&scratch);
    rules.workspace.clone_from(&work);
    let paths = StorePaths {
        git: find_git().unwrap(),
        store: store.clone(),
        workspace: work.clone(),
    };
    let jobs = StoreJobs::new(
        sandboxed(&rules.for_checkpoint_store(&store), halter()),
        paths,
    );
    let opened = within_3_seconds(jobs.open(&clock())).await;
    fs::remove_dir_all(&work).unwrap();
    assert!(opened.is_ok(), "{opened:?}");
    assert!(!store.join(name).exists());
}

const LIMITS: SnapshotLimits = SnapshotLimits::DEFAULT;

/// A git at `at` that does what the real one does, except that it writes to the named pipe
/// `ready` and then never ends when its arguments hold `hangs_at`.
fn hanging_git(at: &Path, ready: &Path, hangs_at: &str) {
    let real = find_git().expect("git is installed");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *{hangs_at}*) echo x > '{}'; exec sleep 60;; esac\nexec '{}' \"$@\"\n",
        ready.display(),
        real.display()
    );
    let made = std::process::Command::new("mkfifo").arg(ready).status();
    assert!(made.expect("mkfifo starts").success());
    write_program(at, &script);
}

#[tokio::test]
async fn a_snapshot_is_the_same_from_either_place() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/a.txt"), "a").unwrap();
    fs::write(scratch.path("work/b.txt"), "b").unwrap();
    let [sandboxed, plain] = both_places(&scratch, &find_git().unwrap(), halter());
    let clock = clock();
    within_3_seconds(sandboxed.open(&clock)).await.unwrap();
    let mut heard = Vec::new();
    let mut hear = |progress| heard.push(progress);
    let first = within_3_seconds(sandboxed.snapshot("s-1", &LIMITS, &clock, &mut hear)).await;
    let first = first.unwrap();
    assert_eq!(first.len(), 40, "{first}");
    let again = within_3_seconds(plain.snapshot("s-1", &LIMITS, &clock, &mut hear)).await;
    assert_eq!(again, Ok(first.clone()));
    fs::write(scratch.path("work/b.txt"), "changed").unwrap();
    let changed = within_3_seconds(sandboxed.snapshot("s-1", &LIMITS, &clock, &mut hear)).await;
    assert_ne!(changed.unwrap(), first);
    let at = |stored| SnapshotProgress { stored, files: 2 };
    assert_eq!((heard.first(), heard.last()), (Some(&at(0)), Some(&at(2))));
}

#[tokio::test]
async fn a_failure_of_a_snapshot_keeps_its_kind_on_the_way_back() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/a.txt"), "a").unwrap();
    let limits = SnapshotLimits { files: 0, ..LIMITS };
    for jobs in both_places(&scratch, &find_git().unwrap(), halter()) {
        within_3_seconds(jobs.open(&clock())).await.unwrap();
        let failed = within_3_seconds(jobs.snapshot("s", &limits, &clock(), &mut |_| ())).await;
        let over = CheckpointFailure::OverLimit { files: 1, bytes: 1 };
        assert_eq!(failed, Err(over));
    }
}

#[tokio::test]
async fn a_snapshot_past_its_time_limit_is_stopped_and_the_first_has_longer() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/a.txt"), "a").unwrap();
    let real = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(real[0].open(&clock())).await.unwrap();

    let ready = store(&scratch).join("ready-first");
    let git = scratch.path("outside/first-git");
    hanging_git(&git, &ready, "--add");
    for jobs in both_places(&scratch, &git, halter()) {
        let clock = clock();
        let mut heard = 0;
        let mut hear = |_| heard += 1;
        let taking = jobs.snapshot("s", &LIMITS, &clock, &mut hear);
        let pass_time = async {
            all_written_to(&ready).await;
            clock.advance_through_sleep(SNAPSHOT_LIMIT).await;
            let rest = LONG_SNAPSHOT_LIMIT.saturating_sub(SNAPSHOT_LIMIT);
            clock.advance_through_sleep(rest).await;
        };
        let (taken, ()) = within_3_seconds(async { tokio::join!(taking, pass_time) }).await;
        assert_eq!(taken, Err(CheckpointFailure::TimedOut));
        assert_eq!(heard, 1);
    }

    within_3_seconds(real[0].snapshot("s", &LIMITS, &clock(), &mut |_| ()))
        .await
        .unwrap();
    let ready = store(&scratch).join("ready-later");
    let git = scratch.path("outside/later-git");
    hanging_git(&git, &ready, "ls-files");
    for jobs in both_places(&scratch, &git, halter()) {
        let clock = clock();
        let mut hear = |_| panic!("only a long snapshot reports");
        let taking = jobs.snapshot("s", &LIMITS, &clock, &mut hear);
        let pass_time = async {
            all_written_to(&ready).await;
            clock.advance_through_sleep(SNAPSHOT_LIMIT).await;
        };
        let (taken, ()) = within_3_seconds(async { tokio::join!(taking, pass_time) }).await;
        assert_eq!(taken, Err(CheckpointFailure::TimedOut));
    }
}
