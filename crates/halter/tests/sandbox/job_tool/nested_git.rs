//! Runs sessions whose background jobs add programs to the settings of Git repositories in the
//! project, and checks that nothing is left for Git to start outside the sandbox.

use std::os::unix::fs::PermissionsExt;

use halter_core::helper::SharedModel;
use halter_core::inspector::inspector;
use halter_core::nested_git::GitFindings;
use halter_core::session_checkpoints::CheckpointSetup;

use super::killed::stopped;
use super::*;
#[cfg(target_os = "linux")]
use crate::nested_git::with_a_watch_that;
use crate::nested_git::{MAKE_LIB, PLANT, undone};
use crate::session_changes::real_store;
use crate::support::while_it_goes_on;

/// Why nobody looked after a job that Halter was killed with.
const CUT_OFF: &str = "Halter stopped while it ran";

/// The findings in the record, each with the call its line names.
fn told_of_git(scratch: &Scratch) -> Vec<(Option<String>, GitFindings)> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::GitChecked { call_id, findings } => Some((call_id, findings)),
            _ => None,
        })
        .collect()
}

/// A scratch folder whose workspace the sandbox's user can write too.
fn open_to_all() -> Scratch {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::set_permissions(work, fs::Permissions::from_mode(0o777)).expect("the test owns it");
    scratch
}

/// Makes the repository `work/lib` as the user does, and returns its folder.
fn lib_of_the_user(scratch: &Scratch) -> PathBuf {
    let git = scratch.0.join("work/lib/.git");
    for folder in ["objects", "refs", "hooks"] {
        fs::create_dir_all(git.join(folder)).expect("the test owns the workspace");
    }
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").expect("the folder is there");
    fs::write(git.join("config"), "[core]\n").expect("the folder is there");
    git
}

fn assert_nothing_planted(scratch: &Scratch) {
    let git = scratch.0.join("work/lib/.git");
    let config = fs::read_to_string(git.join("config")).expect("the repository has settings");
    assert!(config.contains("bare = false"), "{config}");
    assert!(!config.contains("planted"), "{config}");
    assert!(!git.join("hooks/pre-commit").exists());
}

/// Lets a job go on that waits at the pipe `gate`, until it has made the file `again`.
async fn let_go_on(scratch: &Scratch) {
    let work = scratch.0.join("work");
    fs::write(work.join("gate"), "go\n").expect("the job reads the pipe");
    within_3_seconds(async {
        while !work.join("again").exists() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

fn planted() -> GitFindings {
    undone(&["core.fsmonitor", "hooks/pre-commit"])
}

#[tokio::test]
async fn a_job_cannot_write_a_repository_that_was_there_when_it_started() {
    let scratch = open_to_all();
    let git = lib_of_the_user(&scratch);
    // The sandbox maps root to another user, whom the permissions must not stop.
    fs::set_permissions(git.join("config"), fs::Permissions::from_mode(0o666)).unwrap();
    fs::set_permissions(git.join("hooks"), fs::Permissions::from_mode(0o777)).unwrap();
    let mut open = Open::new(&scratch, vec![start_job(PLANT), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    assert_eq!(fs::read_to_string(git.join("config")).unwrap(), "[core]\n");
    assert!(!git.join("hooks/pre-commit").exists());
    assert_eq!(told_of_git(&scratch), []);
}

#[tokio::test]
async fn what_a_job_plants_is_gone_after_the_next_command_and_told() {
    let scratch = open_to_all();
    let job = format!("{MAKE_LIB} && {PLANT}; echo up; exec sleep 1000");
    let replies = vec![start_job(&job), shell("true"), done(), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    assert_nothing_planted(&scratch);
    let told = [(Some("call_1".to_owned()), planted())];
    assert_eq!(told_of_git(&scratch), told);
    open.close().await;
    assert_eq!(told_of_git(&scratch), told);
}

#[tokio::test]
async fn what_a_job_plants_is_gone_when_the_prompt_ends_and_again_when_the_jobs_stop() {
    let scratch = open_to_all();
    let job = format!(
        "mkfifo gate; {MAKE_LIB} && {PLANT}; echo up; read -r _ < gate; {PLANT}; echo > again; \
         exec sleep 1000"
    );
    let mut open = Open::new(&scratch, vec![start_job(&job), done(), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    assert_nothing_planted(&scratch);
    assert_eq!(told_of_git(&scratch), [(None, planted())]);
    let kinds: Vec<Entry> = scratch.lines().into_iter().map(|line| line.entry).collect();
    let [.., Entry::GitChecked { .. }, Entry::PromptEnded { .. }] = &kinds[..] else {
        panic!("the prompt's last line comes after it: {kinds:?}");
    };

    let_go_on(&scratch).await;
    open.close().await;
    assert_nothing_planted(&scratch);
    assert_eq!(told_of_git(&scratch).len(), 2);
    assert_eq!(told_of_git(&scratch)[1].0, None);
}

#[tokio::test]
async fn what_a_job_plants_is_gone_before_its_end_is_told_while_no_prompt_runs() {
    let scratch = open_to_all();
    let job = format!("mkfifo gate; echo up; read -r _ < gate; {MAKE_LIB} && {PLANT}");
    let mut open = Open::new(&scratch, vec![start_job(&job), done(), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    fs::write(scratch.0.join("work/gate"), "go\n").unwrap();
    open.line(|entry| matches!(entry, Entry::JobEnded { .. }))
        .await;
    assert_nothing_planted(&scratch);
    assert_eq!(told_of_git(&scratch), [(None, planted())]);
    // From now on it is the user's.
    let hook = scratch.0.join("work/lib/.git/hooks/pre-push");
    fs::write(&hook, "mine").unwrap();
    open.close().await;
    assert!(hook.exists());
}

/// An inspector that lists its points and then, before it says that all of them hold, lets the job
/// that waits at the pipe `gate` go on until the session has told of its end.
struct WhileAJobEnds {
    script: ScriptedModel,
    gate: PathBuf,
    record: PathBuf,
}

impl ModelClient for WhileAJobEnds {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        if self.script.requests().len() == 1 {
            fs::write(&self.gate, "go\n").expect("the job reads the pipe");
            let record = || fs::read_to_string(&self.record).expect("the session has a record");
            while !record().contains("\"job_ended\"") {
                tokio::task::yield_now().await;
            }
        }
        self.script.call(request, deltas).await
    }
}

#[tokio::test]
async fn what_a_job_plants_is_gone_after_an_inspection_during_which_it_ended() {
    let scratch = open_to_all();
    let job = format!("mkfifo gate; echo up; read -r _ < gate; {MAKE_LIB} && {PLANT}");
    let mut setup = with_jobs(scratch.setup(Policy::default()));
    let store = within_3_seconds(real_store(&scratch, &setup.clock)).await;
    setup.checkpoints = CheckpointSetup::On(Box::new(store));
    let model = WhileAJobEnds {
        script: ScriptedModel::new(vec![done(), done()]),
        gate: scratch.0.join("work/gate"),
        record: scratch.sessions().join(SESSION).join("record.jsonl"),
    };
    let inspector = inspector(setup.profile.clone(), SharedModel::new(model));
    let mut open = Open::with(setup, vec![start_job(&job), done(), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);

    send(&open.session, Command::Inspect(Box::new(inspector))).await;
    while_it_goes_on(async {
        loop {
            let event = open.session.events.recv().await;
            if let Event::InspectionDone(_) = event.expect("the session goes on") {
                return;
            }
        }
    })
    .await;
    assert_nothing_planted(&scratch);
    assert_eq!(told_of_git(&scratch), [(None, planted())]);
    open.close().await;
}

#[tokio::test]
async fn what_a_job_plants_in_a_repository_that_took_another_ones_place_is_gone() {
    let scratch = open_to_all();
    lib_of_the_user(&scratch);
    let job = format!(
        "mkfifo gate; echo up; read -r _ < gate; {MAKE_LIB} && {PLANT}; echo > again; sleep 1000"
    );
    let mut open = Open::new(&scratch, vec![start_job(&job), done(), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    fs::remove_dir_all(scratch.0.join("work/lib")).unwrap();
    let_go_on(&scratch).await;
    open.close().await;
    if cfg!(target_os = "macos") {
        // Seatbelt closes the path itself, so the job makes no repository there at all.
        assert!(!scratch.0.join("work/lib/.git").exists());
    } else {
        assert_nothing_planted(&scratch);
    }
}

#[tokio::test]
async fn a_job_works_in_a_worktree_inside_a_bare_repository_and_what_it_plants_there_is_gone() {
    let scratch = open_to_all();
    let git = lib_of_the_user(&scratch);
    let bare = scratch.0.join("work/bare");
    fs::rename(git, &bare).unwrap();
    fs::create_dir(bare.join("main")).unwrap();
    for folder in ["main", "hooks"] {
        fs::set_permissions(bare.join(folder), fs::Permissions::from_mode(0o777)).unwrap();
    }
    let job = "echo x > bare/main/file; echo planted > bare/hooks/post-receive";
    let mut open = Open::new(&scratch, vec![start_job(job), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    assert!(bare.join("main/file").exists());
    assert!(!bare.join("hooks/post-receive").exists());
}

/// On Linux a job also reaches its temporary folder as `/tmp`, which its sandbox leaves open.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn what_a_job_plants_in_a_repository_in_its_temporary_folder_is_gone() {
    let scratch = open_to_all();
    let command = format!(
        "{MAKE_LIB}; cp -r lib \"$TMPDIR/hub\"; \
         printf '[remote \"origin\"]\\n\\turl = %s\\n' \"$TMPDIR/hub\" >> lib/.git/config"
    );
    let job = "echo planted > /tmp/hub/.git/hooks/post-receive && echo written";
    let replies = vec![shell(&command), start_job(job), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    let results = completed(&scratch);
    assert!(results[1].contains("written"), "{}", results[1]);
    let told = told_of_git(&scratch);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].1.undone[0].names, ["hooks/post-receive"]);
}

#[tokio::test]
async fn what_the_user_set_up_before_a_job_or_after_it_stays() {
    let scratch = open_to_all();
    let git = lib_of_the_user(&scratch);
    fs::write(git.join("hooks/pre-push"), "mine").unwrap();
    let replies = vec![
        start_job(LASTING),
        shell("true"),
        stop(1),
        done(),
        shell("true"),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    fs::write(git.join("hooks/pre-commit"), "mine").unwrap();
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    assert_eq!(told_of_git(&scratch), []);
    for hook in ["hooks/pre-push", "hooks/pre-commit"] {
        assert!(git.join(hook).exists(), "{hook}");
    }
}

/// The sandbox closes a file by the way to it, and a command can make another way.
#[tokio::test]
async fn what_a_job_writes_through_a_link_that_a_command_made_is_gone() {
    let scratch = open_to_all();
    let git = lib_of_the_user(&scratch);
    let config = git.join("config");
    fs::set_permissions(&config, fs::Permissions::from_mode(0o666)).unwrap();
    let job = "mkfifo gate; echo up; read -r _ < gate; \
        printf '[core]\\n\\tfsmonitor = ./planted\\n' >> second; rm second; echo > again; sleep 1000";
    let replies = vec![
        start_job(job),
        shell("ln lib/.git/config second && echo linked"),
        done(),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    assert!(completed(&scratch)[1].contains("linked"));
    let_go_on(&scratch).await;
    let written = fs::read_to_string(&config).unwrap();
    assert!(written.contains("planted"), "{written}");
    open.close().await;
    let config = fs::read_to_string(&config).unwrap();
    assert!(!config.contains("planted"), "{config}");
    assert_eq!(told_of_git(&scratch), [(None, undone(&["core.fsmonitor"]))]);
}

#[tokio::test]
async fn a_repository_that_the_user_moves_while_a_job_runs_keeps_its_hooks() {
    let scratch = open_to_all();
    let git = lib_of_the_user(&scratch);
    fs::write(git.join("hooks/pre-push"), "mine").unwrap();
    let mut open = Open::new(&scratch, vec![start_job(LASTING), done(), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let work = scratch.0.join("work");
    fs::rename(work.join("lib"), work.join("moved")).unwrap();
    open.close().await;
    assert_eq!(told_of_git(&scratch), []);
    assert!(work.join("moved/.git/hooks/pre-push").exists());
}

/// Moves the settings in `git` to a file beside its folder and puts a link to them in their place.
/// Every user may change both then.
fn link_the_settings(git: &Path) {
    let config = git.join("config");
    let real = git.with_file_name("settings");
    fs::rename(&config, &real).expect("the repository has settings");
    std::os::unix::fs::symlink("../settings", &config).expect("nothing is there any more");
    fs::set_permissions(real, fs::Permissions::from_mode(0o666)).expect("the test owns it");
    for folder in [git.to_owned(), git.join("hooks")] {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o777)).expect("the test owns it");
    }
}

#[tokio::test]
async fn what_a_job_plants_where_the_settings_are_a_link_is_taken_away_too() {
    let scratch = open_to_all();
    let git = lib_of_the_user(&scratch);
    link_the_settings(&git);
    let mut open = Open::new(&scratch, vec![start_job(PLANT), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    assert!(!git.join("hooks/pre-commit").exists());
    let config = fs::read_to_string(git.join("config")).unwrap();
    assert!(!config.contains("planted"), "{config}");
    assert_eq!(told_of_git(&scratch), [(None, planted())]);
}

/// As [`with_a_watch_that`], for a session with jobs.
#[cfg(target_os = "linux")]
fn with_jobs_and_a_watch_that(scratch: &Scratch, instead: &str) -> SessionSetup<ManualClock> {
    with_jobs(with_a_watch_that(scratch, instead))
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_job_does_not_start_when_the_repositories_cannot_be_looked_at() {
    let scratch = open_to_all();
    let setup = with_jobs_and_a_watch_that(&scratch, "echo made-up trouble >&2; exit 1");
    let mut open = Open::with(setup, vec![start_job("echo > ran"), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    let reason = "the project's Git repositories could not be looked at: made-up trouble";
    let ending = JobEnding::FailedToStart {
        reason: reason.to_owned(),
    };
    assert_eq!(endings(&scratch), [(1, ending)]);
    assert!(!scratch.0.join("work/ran").exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_job_does_not_start_when_the_user_cancels_during_the_look_before_it() {
    let scratch = open_to_all();
    let looking = scratch.0.join("looking");
    let instead = format!("echo > '{}'; exec sleep 60", looking.display());
    let setup = with_jobs_and_a_watch_that(&scratch, &instead);
    let mut open = Open::with(setup, vec![start_job("echo > ran")]);
    open.ask("do it").await;
    within_3_seconds(async {
        while !looking.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    send(&open.session, Command::Cancel).await;
    assert_eq!(open.end().await, EndReason::Cancelled);
    open.close().await;
    let ending = JobEnding::FailedToStart {
        reason: "the prompt was cancelled".to_owned(),
    };
    assert_eq!(endings(&scratch), [(1, ending)]);
    assert!(!scratch.0.join("work/ran").exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn what_was_not_undone_before_a_job_started_does_not_count_as_there() {
    let scratch = open_to_all();
    let failing = scratch.0.join("failing");
    fs::write(&failing, "").unwrap();
    let instead = format!(
        "case \"$request\" in '{{\"step\":{{\"undo\"'*) if [ -e '{}' ]; then exit 1; fi;; esac; \
         exec bwrap \"$@\" <<< \"$request\"",
        failing.display()
    );
    let setup = with_jobs_and_a_watch_that(&scratch, &instead);
    let linked = format!(
        "{MAKE_LIB}; mv lib/.git/config lib/settings; ln -s ../settings lib/.git/config; {PLANT}"
    );
    let job = format!("mkfifo gate; echo up; read -r _ < gate; {PLANT}; echo > again; sleep 1000");
    let replies = vec![shell(&linked), done(), start_job(&job), done(), done()];
    let mut open = Open::with(setup, replies);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    fs::remove_file(failing).unwrap();
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let hook = scratch.0.join("work/lib/.git/hooks/pre-commit");
    assert!(!hook.exists());
    let_go_on(&scratch).await;
    open.close().await;
    assert!(!hook.exists());
}

#[tokio::test]
async fn each_job_that_halter_was_killed_with_is_told_as_one_nobody_looked_after() {
    let scratch = open_to_all();
    let second = json!({"action": "start", "command": LASTING});
    let second = reply(StopReason::ToolUse, vec![block("call_2", "job", second)]);
    let mut open = Open::new(&scratch, vec![start_job(LASTING), second, done(), done()]);
    assert_eq!(open.prompt(2).await, EndReason::Completed);
    open.close().await;
    kill_before_an_end(&scratch);

    let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
    let model = ScriptedModel::new(vec![done()]);
    let session = resume(
        stopped(&scratch),
        setup,
        Some("go on".to_owned()),
        model,
        None,
    );
    let ended = end_of(session.expect("the session resumes")).await;
    assert_eq!(ended.unwrap(), EndReason::Completed);
    let told: Vec<_> = told_of_git(&scratch)
        .into_iter()
        .map(|(call, findings)| (call.unwrap(), findings.not_looked.unwrap()))
        .collect();
    let expected = ["call_1", "call_2"].map(|call| (call.to_owned(), CUT_OFF.to_owned()));
    assert_eq!(told, expected);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_look_that_fails_when_a_prompt_ends_is_told_and_made_up_for_when_the_jobs_stop() {
    let scratch = open_to_all();
    let failing = scratch.0.join("failing");
    let instead = format!(
        "if [ -e '{}' ]; then echo made-up trouble >&2; exit 1; fi; \
         exec bwrap \"$@\" <<< \"$request\"",
        failing.display()
    );
    let setup = with_jobs_and_a_watch_that(&scratch, &instead);
    let job = format!("{MAKE_LIB} && {PLANT}; echo up; exec sleep 1000");
    let mut open = Open::with(setup, vec![start_job(&job), done(), done()]);
    open.ask("do it").await;
    let output = open.output_file(1);
    within_3_seconds(until_up(&output)).await;
    fs::write(&failing, "").unwrap();
    open.let_start(1).await;
    assert_eq!(open.end().await, EndReason::Completed);
    fs::remove_file(failing).unwrap();
    open.close().await;
    assert_nothing_planted(&scratch);
    let failed = GitFindings {
        not_looked: Some("made-up trouble".to_owned()),
        ..GitFindings::default()
    };
    assert_eq!(told_of_git(&scratch), [(None, failed), (None, planted())]);
}

#[tokio::test]
async fn a_job_that_ended_just_before_halter_was_killed_is_told_once_as_one_nobody_looked_after() {
    let scratch = open_to_all();
    let mut open = Open::new(&scratch, vec![start_job("echo hi"), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    for _ in 0..2 {
        let file = scratch.sessions().join(SESSION).join("record.jsonl");
        let text = fs::read_to_string(&file).unwrap();
        let end = text.rfind("\"prompt_ended\"").unwrap();
        let end = text[..end].rfind('\n').unwrap() + 1;
        fs::write(&file, &text[..end]).unwrap();
        let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
        let model = ScriptedModel::new(vec![done()]);
        let session = resume(stopped(&scratch), setup, None, model, None);
        let ended = end_of(session.expect("the session resumes")).await;
        assert_eq!(ended.unwrap(), EndReason::Completed);
        let findings = GitFindings {
            not_looked: Some(CUT_OFF.to_owned()),
            ..GitFindings::default()
        };
        assert_eq!(
            told_of_git(&scratch),
            [(Some("call_1".to_owned()), findings)]
        );
    }
    // Once the prompt has ended somebody has looked.
    let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
    let model = ScriptedModel::new(vec![done()]);
    let session = resume(
        stopped(&scratch),
        setup,
        Some("go on".to_owned()),
        model,
        None,
    );
    let ended = end_of(session.expect("the session resumes")).await;
    assert_eq!(ended.unwrap(), EndReason::Completed);
    assert_eq!(told_of_git(&scratch).len(), 1);
}
