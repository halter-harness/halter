//! What only the Linux sandbox of a job does: a home folder put together without its hidden
//! files, a look every second at what its mounts close, and folders that stay in their place
//! while other sandboxes start.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::sorting::SnapshotLimits;
use halter_core::checkpoint_store::store_folder::make_store_folder;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::policy::{PolicyRule, SourcedRule};
use halter_core::restore_files::{Expected, RestoreStep, StepOutcome};
use halter_core::sandbox::bubblewrap::Bubblewrap;
use halter_core::sandbox::file_rules::{FileRules, PolicyPaths, WorkspaceAccess};
use halter_core::sandbox::session_sandbox::SandboxProgram;
use halter_core::tool::shell::{Ending, Shell};
use halter_core::workspace_path::WorkspacePath;

use super::{Gate, LOOK_PAUSE, beside, job_shell, save_as_new, to_its_end};
use crate::server::Place;
use crate::support::{SECRET, clock, environment, exit_code, run, write_program};

const LIMITS: SnapshotLimits = SnapshotLimits::DEFAULT;

/// A home folder with hidden files in it, one below a folder that is not hidden, and links to them.
fn home_with_keys(place: &Place) {
    for folder in [".cargo/registry", ".config/gh", ".config/editor"] {
        fs::create_dir_all(place.path("home").join(folder))
            .expect("the scratch folder is writable");
    }
    for file in [
        ".netrc",
        ".cargo/credentials.toml",
        ".config/gh/hosts.yml",
        ".zsh_history",
    ] {
        fs::write(place.path("home").join(file), SECRET).expect("the scratch folder is writable");
    }
    for file in [".cargo/config.toml", ".config/editor/theme"] {
        fs::write(place.path("home").join(file), "open").expect("the scratch folder is writable");
    }
    for (link, target) in [
        ("notes.txt", ".netrc"),
        ("keys", ".ssh"),
        ("cargo", ".cargo"),
    ] {
        symlink(target, place.path("home").join(link)).expect("the scratch folder is writable");
    }
}

#[tokio::test]
async fn a_hidden_file_of_the_home_folder_that_is_saved_or_made_later_stays_out_of_sight() {
    let place = Place::new();
    home_with_keys(&place);
    let gate = Gate::new(&place);
    let mut shell = job_shell(&place);
    let command = format!(
        "{}; cd {}; ls -A . .config .cargo; \
         for file in .netrc notes.txt keys/id_test .cargo/credentials.toml cargo/credentials.toml \
         .config/gh/hosts.yml .zsh_history .pgpass .docker/config.json; do cat $file; done 2>&1; \
         cat .cargo/config.toml .config/editor/theme diary.txt",
        Gate::WAIT,
        place.path("home").display()
    );
    let mut opened = None;
    let run = to_its_end(&mut shell, &command, async |_| {
        for file in [".netrc", ".cargo/credentials.toml", ".zsh_history"] {
            save_as_new(&place.path("home").join(file), SECRET);
        }
        fs::write(place.path("home/.pgpass"), SECRET).unwrap();
        fs::create_dir(place.path("home/.docker")).unwrap();
        fs::write(place.path("home/.docker/config.json"), SECRET).unwrap();
        opened = Some(gate.open());
    })
    .await;

    assert!(!run.output.contains(SECRET), "{}", run.output);
    let missing = run.output.matches("No such file or directory").count();
    assert_eq!(missing, 9, "{}", run.output);
    assert!(
        run.output.ends_with("openopenthe user's own"),
        "{}",
        run.output
    );
    let listed = run.output.lines().collect::<Vec<_>>();
    for name in [".ssh", ".netrc", "gh", "credentials.toml"] {
        assert!(!listed.contains(&name), "{name}: {}", run.output);
    }
}

#[tokio::test]
async fn a_job_changes_nothing_in_the_home_folder() {
    let place = Place::new();
    home_with_keys(&place);
    let mut shell = job_shell(&place);
    let home = place.path("home").display().to_string();
    let command = format!(
        "cd {home}; for file in new .ssh .cargo/new .cargo/credentials.toml diary.txt; \
         do echo x > $file; done 2>&1; echo written > \"$TMPDIR/own\""
    );
    let run = run(&mut shell, &command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    let refused = run.output.matches("Read-only file system").count();
    assert_eq!(refused, 5, "{}", run.output);
    // Its own temporary folder lies below the home folder and stays writable.
    let own = fs::read_to_string(place.paths.temp.join("own")).unwrap();
    assert_eq!(own, "written\n");
}

fn frozen(place: &Place, path: &str) -> Vec<SourcedRule> {
    vec![SourcedRule {
        rule: PolicyRule::Frozen(path.into()),
        from: place.path("home/.halter/policy.toml"),
    }]
}

#[tokio::test]
async fn a_closed_file_that_the_user_replaces_stops_the_job_and_is_named() {
    let mut place = Place::new();
    fs::write(place.path("work/.env"), SECRET).unwrap();
    place.policy.hidden = vec![place.path("work/.env"), place.path("work/later.env")];
    place.policy.rules = frozen(&place, "notes.txt");
    for (file, is_there) in [
        ("work/.env", true),
        ("work/notes.txt", true),
        ("work/later.env", false),
    ] {
        let mut shell = job_shell(&place);
        // It ignores a polite stop, and the clock never gives it the time for one.
        let command = "trap '' TERM; echo ready; while :; do :; done";
        let run = to_its_end(&mut shell, command, async |clock| {
            assert_eq!(place.path(file).exists(), is_there);
            save_as_new(&place.path(file), SECRET);
            clock.advance_through_sleep(LOOK_PAUSE).await;
        })
        .await;
        assert_eq!(run.ending, Ending::ClosedFileOpened(place.path(file)));
        let named = format!("something else is at {} now", place.path(file).display());
        assert!(run.output.contains(&named), "{}", run.output);
    }
}

#[tokio::test]
async fn a_home_folder_that_is_hidden_or_missing_is_so_for_a_job_too() {
    let mut place = Place::new();
    place.policy.hidden = vec![place.path("home")];
    let diary = place.path("home/diary.txt");
    let command = format!("cat {} 2>&1; echo there", diary.display());
    let hidden = run(&mut job_shell(&place), &command).await;

    place.policy.hidden = Vec::new();
    place.paths.home = place.path("nobody");
    let missing = run(&mut job_shell(&place), "echo up").await;

    assert!(hidden.output.ends_with("there\n"), "{}", hidden.output);
    assert!(
        !hidden.output.contains("the user's own"),
        "{}",
        hidden.output
    );
    assert_eq!(missing.output, "exit code 0\nup\n");
}

#[tokio::test]
async fn a_job_whose_sandbox_fails_to_come_up_says_why() {
    let mut place = Place::new();
    let broken = place.path("outside/broken-bwrap");
    write_program(
        &broken,
        "#!/bin/sh\necho 'bwrap: made-up fault' >&2; exit 1\n",
    );
    let SandboxProgram::Bubblewrap { program, .. } = &mut place.program else {
        unreachable!("this is Linux");
    };
    *program = broken;
    // Nothing was put at the missing `.halter`, which is no sign that somebody took it away.
    let run = run(&mut job_shell(&place), "echo up").await;
    let why = "bwrap: made-up fault".to_owned();
    assert_eq!(run.ending, Ending::CouldNotStart(why));
}

#[tokio::test]
async fn a_job_in_the_home_folder_itself_is_stopped_when_a_hidden_file_is_saved() {
    let mut place = Place::new();
    // The home folder holds Halter's own here, where no session may write.
    let halter = place.path("halter");
    fs::create_dir_all(halter.join("temp/s1")).unwrap();
    fs::create_dir_all(halter.join("cache")).unwrap();
    place.paths.temp = halter.join("temp/s1");
    place.paths.cache = halter.join("cache");
    place.paths.sessions = halter.join("sessions");
    place.paths.outputs = halter.join("sessions/s1/outputs");
    place.paths.profile = halter.join("profile.toml");
    place.paths.halter_home = halter;
    place.paths.workspace = place.path("home");
    let history = place.path("home/.zsh_history");
    fs::write(&history, SECRET).unwrap();

    let mut shell = job_shell(&place);
    let seen = "cat .zsh_history diary.txt; echo; echo ready; sleep 60";
    let run = to_its_end(&mut shell, seen, async |clock| {
        save_as_new(&history, SECRET);
        clock.advance_through_sleep(LOOK_PAUSE).await;
    })
    .await;
    assert_eq!(run.ending, Ending::ClosedFileOpened(history));
    assert!(run.output.contains("the user's own"), "{}", run.output);
    assert!(!run.output.contains(SECRET), "{}", run.output);
}

/// A project in which a job tries to swap the folder `sub` for one with links to a key, at the very
/// moment when Halter has worked out the next sandbox and bubblewrap has not started it.
struct Swap {
    place: Place,
    go: PathBuf,
    swapped: PathBuf,
}

/// What takes the place of the folder: links to a hidden folder and to a hidden file, where a
/// protected folder and a hidden file were.
const SWAP: &str = "mv sub was; mkdir sub; rm -rf sub/config sub/.env; \
                    ln -s ../../home/.ssh sub/config; ln -s ../../home/.ssh/id_test sub/.env";

impl Swap {
    fn new() -> Swap {
        let mut place = Place::new();
        fs::create_dir_all(place.path("work/sub/config")).expect("the scratch folder is writable");
        for (file, text) in [
            ("sub/config/theme", "dark"),
            ("sub/.env", "a hidden value"),
            ("sub/run.sh", "echo hi"),
        ] {
            fs::write(place.path("work").join(file), text).expect("the scratch folder is writable");
        }
        fs::write(place.path("home/.ssh/id_other"), SECRET)
            .expect("the scratch folder is writable");
        place.policy.rules = frozen(&place, "sub/config");
        place.policy.hidden = vec![place.path("work/sub/.env")];
        let [go, swapped] = ["go", "swapped"].map(|name| place.path("work").join(name));
        let made = Command::new("mkfifo").args([&go, &swapped]).status();
        assert!(made.expect("mkfifo is installed").success());
        Swap { place, go, swapped }
    }

    /// What the job runs: it says it is up, waits for the moment, tries the swap and says so.
    fn job() -> String {
        format!(
            "echo ready; read -r _ < go; {{ {SWAP}; }} 2>&1; echo tried; echo > swapped; sleep 60"
        )
    }

    /// A bubblewrap that runs `at_the_moment` before it starts.
    fn bubblewrap(&self, at_the_moment: &str) -> Bubblewrap {
        let SandboxProgram::Bubblewrap { program, entry, .. } = &self.place.program else {
            unreachable!("this is Linux");
        };
        let held = self.place.path("outside/held-bwrap");
        let script = format!(
            "#!/bin/bash\n{at_the_moment}\nexec {} \"$@\"\n",
            program.display()
        );
        write_program(&held, &script);
        Bubblewrap::new(held, entry.clone(), &self.rules())
    }

    /// A bubblewrap that lets the job go on and waits until it has tried.
    fn held_bubblewrap(&self) -> Bubblewrap {
        let [go, swapped] = [&self.go, &self.swapped].map(|pipe| pipe.display());
        self.bubblewrap(&format!("echo > {go}; read -r _ < {swapped}"))
    }

    fn rules(&self) -> FileRules {
        let policy = PolicyPaths::from_policy(&self.place.policy);
        FileRules::for_session(&self.place.paths, &policy, WorkspaceAccess::Writable)
            .expect("the folders are the session's own")
    }

    fn shell(&self, bubblewrap: Bubblewrap) -> Shell {
        Shell::in_bubblewrap(bubblewrap, environment(), self.place.scratch.outputs())
    }

    /// Does `work` while the job runs, and checks that the job tried the swap and got nowhere.
    async fn beside_the_job<T>(&self, work: impl AsyncFnOnce() -> T) -> T {
        let mut job = job_shell(&self.place);
        let (run, done) = beside(&mut job, &Swap::job(), async |_| work().await).await;
        assert!(run.output.contains("tried"), "{}", run.output);
        assert!(run.output.contains("cannot move 'sub'"), "{}", run.output);
        done
    }
}

const READ_BOTH: &str = "cat sub/config/id_other sub/.env sub/config/theme";

#[tokio::test]
async fn a_command_that_starts_while_a_job_swaps_a_folder_reads_nothing_hidden() {
    let swap = Swap::new();
    let mut shell = swap.shell(swap.held_bubblewrap());
    let run = swap
        .beside_the_job(async || run(&mut shell, READ_BOTH).await)
        .await;
    assert!(!run.output.contains(SECRET), "{}", run.output);
    assert!(run.output.ends_with("dark"), "{}", run.output);
}

#[tokio::test]
async fn the_same_swap_by_a_program_outside_shows_the_command_a_hidden_file() {
    let swap = Swap::new();
    let work = swap.place.path("work").display().to_string();
    let mut shell = swap.shell(swap.bubblewrap(&format!("cd {work}; {SWAP}")));
    let run = run(&mut shell, READ_BOTH).await;
    assert!(run.output.contains(SECRET), "{}", run.output);
}

#[tokio::test]
async fn a_script_read_while_a_job_swaps_a_folder_gives_nothing_hidden() {
    let swap = Swap::new();
    let shell = swap
        .shell(swap.held_bubblewrap())
        .writing_only_in(vec![swap.place.path("work"), swap.place.path("home")]);
    let paths = ["sub/config/id_other", "sub/.env", "sub/run.sh"].map(str::to_owned);
    let read = swap
        .beside_the_job(async || {
            shell
                .read_scripts(&swap.place.path("work"), paths.to_vec(), (0, 0))
                .await
        })
        .await;
    match read {
        Ok(read) => {
            let paths: Vec<_> = read.files.iter().map(|file| file.path.as_str()).collect();
            assert_eq!(paths, ["sub/run.sh"]);
        }
        Err(problem) => assert!(!problem.contains(SECRET), "{problem}"),
    }
}

#[tokio::test]
async fn a_snapshot_taken_while_a_job_swaps_a_folder_holds_nothing_hidden() {
    let swap = Swap::new();
    let store = swap.place.path("home/.halter/checkpoints/work-1");
    make_store_folder(&store).unwrap();
    let git = find_git().unwrap();
    let rules = swap.rules().for_checkpoint_store(&store);
    let paths = StorePaths {
        git: git.clone(),
        store: store.clone(),
        workspace: swap.place.path("work"),
    };
    let jobs = |bubblewrap| StoreJobs::new(StorePlace::Bubblewrap(bubblewrap), paths.clone());
    let open = jobs(swap.bubblewrap("").under(&rules));
    open.open(&clock()).await.unwrap();
    let held = jobs(swap.held_bubblewrap().under(&rules));

    let taken = swap
        .beside_the_job(async || held.snapshot("s", &LIMITS, &clock(), &mut |_| {}).await)
        .await;

    taken.expect("the snapshot is taken");
    let everything = Command::new(git)
        .arg("--git-dir")
        .arg(&store)
        .args(["cat-file", "--batch-all-objects", "--batch"])
        .output()
        .unwrap();
    let everything = String::from_utf8_lossy(&everything.stdout);
    assert!(everything.contains("echo hi"), "{everything}");
    assert!(!everything.contains(SECRET), "{everything}");
    assert!(!everything.contains("a hidden value"), "{everything}");
}

#[tokio::test]
async fn a_restore_while_a_job_swaps_a_folder_writes_nothing_outside_the_project() {
    let swap = Swap::new();
    let shell = swap.shell(swap.held_bubblewrap());
    let step = |path: &str| RestoreStep::WriteFile {
        path: WorkspacePath::new(path).unwrap(),
        expected: Expected::Nothing,
        mode: 0o600,
    };
    let outcomes = swap
        .beside_the_job(async || {
            let mut restoration = shell.restore(&swap.place.path("work"))?;
            let mut outcomes = Vec::new();
            for path in ["sub/config/new", "sub/new"] {
                outcomes.push(restoration.take(&step(path), b"put back").await?);
            }
            restoration.finish().await?;
            Ok::<_, String>(outcomes)
        })
        .await
        .expect("the restore runs to its end");
    assert!(matches!(outcomes[1], StepOutcome::Done), "{outcomes:?}");
    let keys: Vec<_> = fs::read_dir(swap.place.path("home/.ssh"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(keys.len(), 2, "{keys:?}");
}

#[tokio::test]
async fn no_command_starts_while_a_protected_path_is_a_link() {
    let place = Place::new();
    let link = place.path("work/.halter");
    let rules = FileRules::for_session(
        &place.paths,
        &PolicyPaths::default(),
        WorkspaceAccess::Writable,
    )
    .unwrap();
    // A session in a folder above this workspace can put it there.
    symlink(place.path("home/.ssh"), &link).unwrap();
    let mut shell = place.scratch.sandboxed_with(&rules);
    let run = run(&mut shell, "cat .halter/id_test").await;
    let Ending::CouldNotStart(reason) = &run.ending else {
        panic!("{run:?}");
    };
    assert!(reason.contains("now leads to"), "{reason}");
}
