//! The checkpoint store's own sandbox: what git can reach there, and how a job on the store
//! starts, fails and ends.

use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use halter_core::checkpoint_store::StoreError;
use halter_core::checkpoint_store::changed_files::ToSnapshot;
use halter_core::checkpoint_store::difference::{AtPath, Difference, SnapshotPair};
use halter_core::checkpoint_store::git_program::{find_git, usable_version};
use halter_core::checkpoint_store::serve_job::{CopyProgress, StorePaths};
use halter_core::checkpoint_store::snapshot::SnapshotProgress;
use halter_core::checkpoint_store::sorting::SnapshotLimits;
use halter_core::checkpoint_store::store_folder::make_store_folder;
use halter_core::checkpoint_store::store_jobs::{
    LONG_SNAPSHOT_LIMIT, OPEN_LIMIT, READ_LIMIT, SNAPSHOT_LIMIT, StoreJobs, StorePlace, TIDY_LIMIT,
};
use halter_core::checkpoint_store::tidying::Tidied;
use halter_core::checkpoints::CheckpointFailure;
#[cfg(target_os = "linux")]
use halter_core::sandbox::bubblewrap::Bubblewrap;
use halter_core::sandbox::file_rules::FileRules;
#[cfg(target_os = "macos")]
use halter_core::sandbox::seatbelt::{Network, Seatbelt};
use halter_core::workspace_path::WorkspacePath;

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
pub(crate) fn both_places(scratch: &Scratch, git: &Path, entry: &Path) -> [StoreJobs; 2] {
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

pub(crate) fn halter() -> &'static Path {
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
async fn a_snapshot_on_a_copy_tells_how_far_it_is_when_thousands_of_files_changed() {
    let scratch = Scratch::new();
    let clock = clock();
    let limits = SnapshotLimits::DEFAULT;
    let [_, jobs] = both_places(&scratch, &find_git().unwrap(), halter());
    jobs.open(&clock).await.unwrap();
    let copied = jobs.copy("one", &limits, &mut |_| ()).await;
    assert_eq!(copied, Ok(()));
    fs::create_dir(scratch.path("work/new")).unwrap();
    for number in 0..5_001 {
        fs::write(scratch.path(&format!("work/new/{number}")), "").unwrap();
    }
    let at = ToSnapshot {
        changed: vec![WorkspacePath::new("new").unwrap()],
        ..ToSnapshot::default()
    };
    let mut heard = Vec::new();
    let mut hear = |progress| heard.push(progress);
    let taken = jobs.snapshot_on_copy(("s-1", "one"), at, &limits, 0, &clock, &mut hear);
    assert!(taken.await.unwrap().is_some());
    let first = SnapshotProgress {
        stored: 0,
        files: 5_001,
    };
    assert_eq!(heard.first(), Some(&first));
    assert_eq!(heard.last().unwrap().stored, 5_000);
}

#[tokio::test]
async fn a_snapshot_on_a_copy_needs_as_much_room_on_the_disk_as_it_is_told() {
    let scratch = Scratch::new();
    let clock = clock();
    let limits = SnapshotLimits::DEFAULT;
    let [_, jobs] = both_places(&scratch, &find_git().unwrap(), halter());
    jobs.open(&clock).await.unwrap();
    jobs.copy("one", &limits, &mut |_| ()).await.unwrap();
    for (least_free, is_taken) in [(u64::MAX, false), (0, true)] {
        let (whose, at) = (("s-1", "one"), ToSnapshot::default());
        let mut quiet = |_| ();
        let taken = jobs.snapshot_on_copy(whose, at, &limits, least_free, &clock, &mut quiet);
        match taken.await {
            Ok(taken) => assert!(taken.is_some() && is_taken),
            Err(CheckpointFailure::LowDisk { .. }) => assert!(!is_taken),
            Err(failure) => panic!("{failure}"),
        }
    }
}

#[tokio::test]
async fn a_copy_and_a_snapshot_on_it_work_in_the_sandbox_and_outside_it() {
    let scratch = Scratch::new();
    let clock = clock();
    let git = find_git().unwrap();
    let limits = SnapshotLimits::DEFAULT;
    fs::write(scratch.path("work/a.txt"), "a").unwrap();
    let mut before = None;
    for (program, jobs) in ["one", "two"]
        .iter()
        .zip(both_places(&scratch, &git, halter()))
    {
        jobs.open(&clock).await.unwrap();
        let at = ToSnapshot {
            changed: vec![WorkspacePath::new("a.txt").unwrap()],
            ..ToSnapshot::default()
        };
        let mut quiet = |_| panic!("only a long snapshot tells how far it is");
        let early =
            jobs.snapshot_on_copy(("s-1", program), at.clone(), &limits, 0, &clock, &mut quiet);
        assert_eq!(early.await, Ok(None));
        let mut heard = Vec::new();
        let mut hear = |progress| heard.push(progress);
        assert_eq!(jobs.copy(program, &limits, &mut hear).await, Ok(()));
        let [CopyProgress::Copied(group)] = heard[..] else {
            panic!("{heard:?}");
        };
        assert!(group.is_whole && group.files == 1, "{group:?}");
        fs::write(scratch.path("work/a.txt"), program).unwrap();
        let taken =
            jobs.snapshot_on_copy(("s-1", program), at.clone(), &limits, 0, &clock, &mut quiet);
        let taken = taken.await.unwrap().unwrap();
        if let Some(before) = before.replace(taken.clone()) {
            let pair = SnapshotPair {
                before,
                after: taken,
            };
            let compared = jobs.compare(&[pair], &clock).await.unwrap();
            assert_eq!(compared[0].as_ref().unwrap().changes.len(), 1);
        }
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

/// The jobs of a bubblewrap that has started the mode and has not tied the sandbox's life to its
/// own yet. The first process inside has `held` open for as long as it runs, and `ready` until it
/// has started. Each is a named pipe in the store. Then bubblewrap itself does `then`.
#[cfg(target_os = "linux")]
fn starting_bubblewrap(scratch: &Scratch, then: &str) -> StoreJobs {
    let store = store(scratch);
    let [ready, held] = ["ready", "held"].map(|name| store.join(name));
    let made = std::process::Command::new("mkfifo")
        .args([&ready, &held])
        .status();
    assert!(made.expect("mkfifo starts").success());
    let program = scratch.path("outside/bwrap");
    let script = format!(
        "#!/bin/sh\nsetsid sh -c \"exec 3>'{}'; echo x > '{}'; exec sleep 60\" >/dev/null &\n{then}\n",
        held.display(),
        ready.display()
    );
    write_program(&program, &script);
    let rules = rules(scratch).for_checkpoint_store(&store);
    StoreJobs::new(
        StorePlace::Bubblewrap(Bubblewrap::new(program, halter().to_owned(), &rules)),
        StorePaths {
            git: find_git().expect("git is installed"),
            store,
            workspace: scratch.path("work"),
        },
    )
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_sandbox_that_is_still_starting_is_stopped_at_the_time_limit() {
    let scratch = Scratch::new();
    let [ready, held] = ["ready", "held"].map(|name| store(&scratch).join(name));
    let jobs = starting_bubblewrap(&scratch, "wait");
    let gone = all_written_to(&held);
    let clock = clock();
    let mut stored = jobs.read(vec!["1".repeat(40)], &clock).await.unwrap();
    let reading = stored.next(&clock);
    let pass_time = async {
        all_written_to(&ready).await;
        clock.advance_through_sleep(READ_LIMIT).await;
    };
    let (read, ()) = within_3_seconds(async { tokio::join!(reading, pass_time) }).await;
    assert_eq!(read, Err(CheckpointFailure::TimedOut));
    within_3_seconds(gone).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_sandbox_that_is_still_starting_is_stopped_when_its_answer_ends() {
    let scratch = Scratch::new();
    let [ready, held] = ["ready", "held"].map(|name| store(&scratch).join(name));
    let jobs = starting_bubblewrap(
        &scratch,
        &format!("read -r _ < '{}'; exec >/dev/null; wait", ready.display()),
    );
    let gone = all_written_to(&held);
    let opened = within_3_seconds(jobs.open(&clock())).await;
    assert!(opened.is_err());
    within_3_seconds(gone).await;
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
        let over = CheckpointFailure::OverLimit { files: 1, bytes: 0 };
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

/// Takes a snapshot of the session `s`.
async fn snapshot(jobs: &StoreJobs) -> String {
    let taken = within_3_seconds(jobs.snapshot("s", &LIMITS, &clock(), &mut |_| ())).await;
    taken.expect("the snapshot is taken")
}

/// The changes between two snapshots, each as its path and what is said of both sides.
async fn changes(jobs: &StoreJobs, before: &str, after: &str) -> Vec<(String, AtPath, AtPath)> {
    let pairs = [SnapshotPair {
        before: before.to_owned(),
        after: after.to_owned(),
    }];
    let compared = within_3_seconds(jobs.compare(&pairs, &clock())).await;
    let [Some(changes)] = &compared.expect("the snapshots are compared")[..] else {
        panic!("the store has both snapshots");
    };
    let changes = changes.changes.iter().cloned();
    changes
        .map(|change| (change.path.to_string(), change.before, change.after))
        .collect()
}

/// The stored contents that a file or a link has.
fn contents_id(at: &AtPath) -> String {
    match at {
        AtPath::File { contents, .. } => contents.clone(),
        AtPath::Link { target } => target.clone(),
        other => panic!("no contents at {other:?}"),
    }
}

#[tokio::test]
async fn each_change_between_two_snapshots_is_told_once_and_its_contents_read_back() {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    let write = |name: &str, contents: &[u8]| fs::write(work.join(name), contents).unwrap();
    write("changed", b"old\n\n");
    write("deleted", b"gone");
    write("moved", b"same");
    write("run", b"#!");
    write("same", b"same");
    fs::set_permissions(work.join("deleted"), fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink("same", work.join("link")).unwrap();
    let [jobs, plain] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();
    let before = snapshot(&jobs).await;

    let large: Vec<u8> = (0..300_000_u32).flat_map(u32::to_le_bytes).collect();
    write("changed", &large);
    fs::remove_file(work.join("deleted")).unwrap();
    fs::rename(work.join("moved"), work.join("renamed")).unwrap();
    fs::set_permissions(work.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(work.join("link")).unwrap();
    write("link", b"");
    let after = snapshot(&jobs).await;

    let changes = changes(&jobs, &before, &after).await;
    let kinds: Vec<(&str, String, String)> = changes
        .iter()
        .map(|(path, before, after)| (path.as_str(), kind(before), kind(after)))
        .collect();
    let expected = [
        ("changed", "file 644", "file 644"),
        ("deleted", "file 600", "nothing"),
        ("link", "link", "file 644"),
        ("moved", "file 644", "nothing"),
        ("renamed", "nothing", "file 644"),
        ("run", "file 644", "file 755"),
    ];
    assert_eq!(
        kinds,
        expected.map(|(path, before, after)| (path, before.to_owned(), after.to_owned()))
    );

    let wanted = vec![
        contents_id(&changes[0].1),
        contents_id(&changes[0].2),
        contents_id(&changes[2].2),
        "0".repeat(40),
        "HEAD".to_owned(),
        contents_id(&changes[2].1),
    ];
    let held = [
        Some(b"old\n\n".to_vec()),
        Some(large),
        Some(Vec::new()),
        None,
        None,
        Some(b"same".to_vec()),
    ];
    for jobs in [&jobs, &plain] {
        let mut stored = jobs.read(wanted.clone(), &clock()).await.unwrap();
        for contents in &held {
            let read = within_3_seconds(stored.next(&clock())).await;
            assert!(
                read.as_ref() == Ok(contents),
                "{:?}",
                contents.as_ref().map(Vec::len)
            );
        }
        let past_the_end = within_3_seconds(stored.next(&clock())).await;
        assert!(past_the_end.is_err());
    }
}

fn kind(at: &AtPath) -> String {
    match at {
        AtPath::File { mode, .. } => format!("file {mode:o}"),
        AtPath::Link { .. } => "link".to_owned(),
        AtPath::Repository => "repository".to_owned(),
        AtPath::Nothing => "nothing".to_owned(),
        AtPath::NotCovered => "not covered".to_owned(),
    }
}

#[tokio::test]
async fn a_path_whose_coverage_changed_is_not_called_created_or_deleted() {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    fs::create_dir_all(work.join("out/deep")).unwrap();
    fs::write(work.join("out/deep/built"), "x").unwrap();
    fs::write(work.join("out-2"), "x").unwrap();
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();
    let covered = snapshot(&jobs).await;
    fs::write(work.join(".gitignore"), "out/\n").unwrap();
    fs::remove_file(work.join("out-2")).unwrap();
    let ignored = snapshot(&jobs).await;
    for (before, after, file, ignore) in [(&covered, &ignored, 1, 2), (&ignored, &covered, 2, 1)] {
        let changes = changes(&jobs, before, after).await;
        let side = |(path, before, after): &(String, AtPath, AtPath), side| {
            (path.clone(), kind(if side == 1 { before } else { after }))
        };
        let at = |number: usize, which| side(&changes[number], which);
        assert_eq!(changes.len(), 3);
        assert_eq!(at(0, file), (".gitignore".to_owned(), "nothing".to_owned()));
        assert_eq!(at(1, ignore), ("out-2".to_owned(), "nothing".to_owned()));
        assert_eq!(at(2, file).1, "file 644");
        assert_eq!(
            at(2, ignore),
            ("out/deep/built".to_owned(), "not covered".to_owned())
        );
    }
}

#[tokio::test]
async fn a_pair_with_a_snapshot_the_store_no_longer_has_gives_no_changes() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/a.txt"), "a").unwrap();
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();
    let kept = snapshot(&jobs).await;
    let gone = "1".repeat(40);
    let pair = |before: &String, after: &String| SnapshotPair {
        before: before.clone(),
        after: after.clone(),
    };
    let pairs = [
        pair(&kept, &gone),
        pair(&gone, &kept),
        pair(&kept, &kept),
        pair(&"--output=x".to_owned(), &kept),
    ];
    let compared = within_3_seconds(jobs.compare(&pairs, &clock())).await;
    assert_eq!(
        compared,
        Ok(vec![None, None, Some(Difference::default()), None])
    );
}

#[tokio::test]
async fn comparing_and_reading_end_at_their_time_limit() {
    let scratch = Scratch::new();
    let ready = store(&scratch).join("ready");
    let git = scratch.path("outside/git");
    hanging_git(&git, &ready, "cat-file");
    let [jobs, _] = both_places(&scratch, &git, halter());
    let clock = clock();
    let pass_time = async || {
        all_written_to(&ready).await;
        clock.advance_through_sleep(READ_LIMIT).await;
    };
    let id = "1".repeat(40);
    let pairs = [SnapshotPair {
        before: id.clone(),
        after: id.clone(),
    }];
    let comparing = jobs.compare(&pairs, &clock);
    let (compared, ()) = within_3_seconds(async { tokio::join!(comparing, pass_time()) }).await;
    assert_eq!(compared, Err(CheckpointFailure::TimedOut));
    let mut stored = jobs.read(vec![id], &clock).await.unwrap();
    let reading = stored.next(&clock);
    let (read, ()) = within_3_seconds(async { tokio::join!(reading, pass_time()) }).await;
    assert_eq!(read, Err(CheckpointFailure::TimedOut));
}

#[tokio::test]
async fn a_request_that_is_never_read_ends_at_its_time_limit() {
    let scratch = Scratch::new();
    let ready = store(&scratch).join("ready");
    let made = std::process::Command::new("mkfifo").arg(&ready).status();
    assert!(made.unwrap().success());
    let program = scratch.path("outside/reads-nothing");
    let ready_name = ready.display();
    write_program(
        &program,
        &format!("#!/bin/sh\necho x > '{ready_name}'\nexec sleep 60\n"),
    );
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), &program);
    let clock = clock();
    // More than a pipe holds.
    let contents = vec!["1".repeat(40); 5_000];
    let pass_time = async {
        all_written_to(&ready).await;
        clock.advance_through_sleep(READ_LIMIT).await;
    };
    let reading = jobs.read(contents, &clock);
    let (read, ()) = within_3_seconds(async { tokio::join!(reading, pass_time) }).await;
    assert_eq!(read.err(), Some(CheckpointFailure::TimedOut));
}

#[tokio::test]
async fn a_read_past_its_time_limit_leaves_no_process_behind() {
    let scratch = Scratch::new();
    let [ready, held] = ["ready", "held"].map(|name| store(&scratch).join(name));
    let made = std::process::Command::new("mkfifo")
        .args([&ready, &held])
        .status();
    assert!(made.unwrap().success());
    // It has one named pipe open for as long as it runs.
    let program = scratch.path("outside/holds");
    let script = format!(
        "#!/bin/sh\nexec 3>'{}'\necho x > '{}'\nexec sleep 60\n",
        held.display(),
        ready.display()
    );
    write_program(&program, &script);
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), &program);
    let clock = clock();
    let gone = all_written_to(&held);
    let mut stored = jobs.read(vec!["1".repeat(40)], &clock).await.unwrap();
    let reading = stored.next(&clock);
    let pass_time = async {
        all_written_to(&ready).await;
        clock.advance_through_sleep(READ_LIMIT).await;
    };
    let (read, ()) = within_3_seconds(async { tokio::join!(reading, pass_time) }).await;
    assert_eq!(read, Err(CheckpointFailure::TimedOut));
    within_3_seconds(gone).await;
    let again = within_3_seconds(stored.next(&clock)).await;
    assert!(again.is_err(), "{again:?}");
}

#[tokio::test]
async fn contents_in_a_folder_that_cannot_be_searched_are_not_called_gone() {
    let id = "1".repeat(40);
    for kept_out_of in ["11", "pack"] {
        let scratch = Scratch::new();
        let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
        within_3_seconds(jobs.open(&clock())).await.unwrap();
        let folder = store(&scratch).join("objects").join(kept_out_of);
        if folder.exists() {
            fs::remove_dir(&folder).unwrap();
        }
        // A closed folder would not keep the superuser out. A file in its place does.
        fs::write(&folder, "").unwrap();
        let mut stored = jobs.read(vec![id.clone()], &clock()).await.unwrap();
        let read = within_3_seconds(stored.next(&clock())).await;
        assert!(
            matches!(read, Err(CheckpointFailure::GitFailed { .. })),
            "{kept_out_of}: {read:?}"
        );
    }
}

#[tokio::test]
async fn contents_that_are_damaged_are_not_called_gone() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/a.txt"), "a").unwrap();
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();
    snapshot(&jobs).await;
    // The id git gives a file that holds "a".
    let id = "2e65efe2a145dda7ee51d1741299f848e5bf752e";
    let object = store(&scratch)
        .join("objects")
        .join(&id[..2])
        .join(&id[2..]);
    fs::set_permissions(&object, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&object, "").unwrap();
    let mut stored = jobs.read(vec![id.to_owned()], &clock()).await.unwrap();
    let read = within_3_seconds(stored.next(&clock())).await;
    assert!(
        matches!(read, Err(CheckpointFailure::GitFailed { .. })),
        "{read:?}"
    );
}

#[tokio::test]
async fn a_store_that_cannot_be_read_says_why() {
    let scratch = Scratch::new();
    let program = program_without_modes(&scratch);
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), &program);
    let mut stored = jobs.read(vec!["1".repeat(40)], &clock()).await.unwrap();
    let read = within_3_seconds(stored.next(&clock())).await;
    let Err(CheckpointFailure::GitFailed { problem }) = read else {
        panic!("a program with no snapshot mode reads nothing: {read:?}");
    };
    assert_eq!(problem, "no mode snapshot-entry");
    // This store was never made, so its git ends at once.
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    let mut stored = jobs.read(vec!["1".repeat(40)], &clock()).await.unwrap();
    let read = within_3_seconds(stored.next(&clock())).await;
    assert!(
        matches!(read, Err(CheckpointFailure::GitFailed { .. })),
        "{read:?}"
    );
}

#[tokio::test]
async fn a_store_is_tidied_the_same_from_either_place() {
    for place in [0, 1] {
        let scratch = Scratch::new();
        fs::write(scratch.path("work/a.txt"), "a").unwrap();
        let jobs = &both_places(&scratch, &find_git().unwrap(), halter())[place];
        within_3_seconds(jobs.open(&clock())).await.unwrap();
        let id = snapshot(jobs).await;
        // The mode that runs here has the system's clock, so nothing is 30 days old.
        let tidied = within_3_seconds(jobs.tidy(30, &clock())).await;
        let expected = Tidied {
            dropped_sessions: 0,
            packed: true,
        };
        assert_eq!(tidied, Ok(expected));
        assert!(store(&scratch).join("swept").exists());
        assert_eq!(changes(jobs, &id, &id).await, []);
        let again = within_3_seconds(jobs.tidy(30, &clock())).await;
        assert_eq!(again, Ok(Tidied::default()));
    }
}

#[tokio::test]
async fn snapshots_go_on_while_the_store_is_packed() {
    let scratch = Scratch::new();
    let ready = store(&scratch).join("ready");
    let git = scratch.path("outside/git");
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();
    fs::write(scratch.path("work/a.txt"), "a").unwrap();
    snapshot(&jobs).await;
    hanging_git(&git, &ready, "pack-objects");
    let [packing, _] = both_places(&scratch, &git, halter());
    let clock_of_packing = clock();
    let beside = Box::pin(async {
        all_written_to(&ready).await;
        fs::write(scratch.path("work/a.txt"), "b").unwrap();
        snapshot(&jobs).await;
        clock_of_packing.advance_through_sleep(TIDY_LIMIT).await;
    });
    let tidying = Box::pin(packing.tidy(30, &clock_of_packing));
    let (tidied, ()) = within_3_seconds(async { tokio::join!(tidying, beside) }).await;
    assert_eq!(tidied, Err(CheckpointFailure::TimedOut));
}
