//! Files put back inside the sandbox: the file rules hold for a restore as they do for a command.

use std::fs;

use halter_core::restore_files::{Expected, LeftAlone, RestoreStep, StepOutcome};
use halter_core::sha256::sha256_hex;
use halter_core::tool::shell::Shell;
use halter_core::workspace_path::WorkspacePath;

use crate::support::{Scratch, within_3_seconds};

fn path(text: &str) -> WorkspacePath {
    WorkspacePath::new(text).expect("the made-up path is sound")
}

fn write_file(at: &str, expected: Expected) -> RestoreStep {
    RestoreStep::WriteFile {
        path: path(at),
        expected,
        mode: 0o600,
    }
}

/// Takes the steps in one restore and returns their outcomes.
async fn restore(
    shell: &Shell,
    scratch: &Scratch,
    steps: &[(RestoreStep, &str)],
) -> Vec<StepOutcome> {
    let work = async {
        let mut restoration = shell.restore(&scratch.path("work"))?;
        let mut outcomes = Vec::new();
        for (step, contents) in steps {
            outcomes.push(restoration.take(step, contents.as_bytes()).await?);
        }
        restoration.finish().await?;
        Ok::<_, String>(outcomes)
    };
    within_3_seconds(work)
        .await
        .expect("the restore should run to its end")
}

#[tokio::test]
async fn files_are_put_back_the_same_with_and_without_the_sandbox() {
    for sandboxed in [false, true] {
        let scratch = Scratch::new();
        let shell = if sandboxed {
            scratch.sandboxed()
        } else {
            scratch.unsandboxed()
        };
        fs::write(scratch.path("work/changed"), "new").unwrap();
        fs::create_dir(scratch.path("work/made")).unwrap();
        fs::write(scratch.path("work/made/a"), "made").unwrap();
        let hash = |text: &str| Expected::File {
            sha256: sha256_hex(text.as_bytes()),
        };
        let large = "0123456789abcdef".repeat(20_000);
        let steps = [
            (
                RestoreStep::Remove {
                    path: path("made/a"),
                    expected: hash("made"),
                    stays: Vec::new(),
                },
                "",
            ),
            (write_file("changed", hash("new")), "old\n"),
            (write_file("back/large", Expected::Nothing), large.as_str()),
            (RestoreStep::RemoveEmptyFolder { path: path("made") }, ""),
        ];
        let outcomes = restore(&shell, &scratch, &steps).await;
        assert_eq!(outcomes, vec![StepOutcome::Done; 4], "sandbox: {sandboxed}");
        assert_eq!(
            fs::read_to_string(scratch.path("work/changed")).unwrap(),
            "old\n"
        );
        assert_eq!(
            fs::read_to_string(scratch.path("work/back/large")).unwrap(),
            large
        );
        assert!(!scratch.path("work/made").exists());
    }
}

#[tokio::test]
async fn a_protected_path_is_not_put_back() {
    let plain = Scratch::new();
    let steps = [
        (write_file(".git/hooks/pre-commit", Expected::Nothing), "x"),
        (write_file(".git/hooks/new/run", Expected::Nothing), "x"),
        (write_file("notes.txt", Expected::Nothing), "x"),
    ];
    let outcomes = restore(&plain.unsandboxed(), &plain, &steps).await;
    assert_eq!(outcomes, vec![StepOutcome::Done; 3], "without the sandbox");

    let scratch = Scratch::new();
    let outcomes = restore(&scratch.sandboxed(), &scratch, &steps).await;
    for outcome in &outcomes[..2] {
        assert!(
            matches!(outcome, StepOutcome::LeftAlone(LeftAlone::Refused { .. })),
            "{outcomes:?}"
        );
    }
    assert_eq!(outcomes[2], StepOutcome::Done, "the restore goes on");
    let hooks = fs::read_dir(scratch.path("work/.git/hooks")).unwrap();
    assert_eq!(hooks.count(), 0);
    // Nothing the sandbox blocked is left behind.
    assert!(!scratch.path("work/.git/config").exists());
}

#[tokio::test]
async fn a_restore_removes_a_planted_repository_that_stops_commands() {
    let scratch = Scratch::new();
    let head = "ref: refs/heads/main\n";
    fs::write(scratch.path("work/HEAD"), head).unwrap();
    fs::create_dir(scratch.path("work/objects")).unwrap();
    let step = RestoreStep::Remove {
        path: path("HEAD"),
        expected: Expected::File {
            sha256: sha256_hex(head.as_bytes()),
        },
        stays: Vec::new(),
    };
    let outcomes = restore(&scratch.sandboxed(), &scratch, &[(step, "")]).await;
    assert_eq!(outcomes, [StepOutcome::Done]);
    assert!(!scratch.path("work/HEAD").exists());
}

#[tokio::test]
async fn a_workspace_that_is_gone_cannot_be_restored() {
    let scratch = Scratch::new();
    let missing = scratch.unsandboxed().restore(&scratch.path("missing"));
    let problem = missing.err().expect("there is no such workspace");
    assert!(problem.contains("cannot be opened"), "{problem}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_restore_mode_that_goes_away_is_reported_with_its_last_words() {
    use halter_core::sandbox::bubblewrap::Bubblewrap;

    let scratch = Scratch::new();
    let program = scratch.path("outside/no-modes");
    let script = "#!/bin/sh\necho \"no mode $1\" >&2\nexit 1\n";
    crate::support::write_program(&program, script);
    let bubblewrap = Bubblewrap::new("bwrap".into(), program, &scratch.rules());
    let shell = Shell::in_bubblewrap(bubblewrap, crate::support::environment(), scratch.outputs());
    let mut restoration = shell.restore(&scratch.path("work")).unwrap();
    let step = write_file("a.txt", Expected::Nothing);
    let problem = within_3_seconds(restoration.take(&step, b"a"))
        .await
        .unwrap_err();
    assert_eq!(problem, "no mode restore-entry");
    assert!(!scratch.path("work/a.txt").exists());
    assert!(within_3_seconds(restoration.finish()).await.is_err());
}

#[tokio::test]
async fn a_step_on_a_protected_file_that_is_there_is_refused() {
    let scratch = Scratch::new();
    let config = scratch.path("work/.git/config");
    fs::write(&config, "[core]\n").unwrap();
    let expected = || Expected::File {
        sha256: sha256_hex(b"[core]\n"),
    };
    let remove = RestoreStep::Remove {
        path: path(".git/config"),
        expected: expected(),
        stays: Vec::new(),
    };
    let steps = [(write_file(".git/config", expected()), "x"), (remove, "")];
    for outcome in restore(&scratch.sandboxed(), &scratch, &steps).await {
        assert!(
            matches!(outcome, StepOutcome::LeftAlone(LeftAlone::Refused { .. })),
            "{outcome:?}"
        );
    }
    assert_eq!(fs::read_to_string(config).unwrap(), "[core]\n");
}

#[tokio::test]
async fn a_file_that_stops_every_command_is_left_for_the_user_by_a_restore() {
    let scratch = Scratch::new();
    let pointer = scratch.path("work/.git/commondir");
    fs::write(&pointer, "..\n").unwrap();
    let steps = [(write_file("notes.txt", Expected::Nothing), "x")];
    let shell = scratch.sandboxed_with(&scratch.rules_with_git_pointers());
    let outcomes = restore(&shell, &scratch, &steps).await;
    assert_eq!(outcomes, [StepOutcome::Done]);
    assert_eq!(fs::read_to_string(pointer).unwrap(), "..\n");
}

#[tokio::test]
async fn a_restore_cannot_point_git_at_settings_of_its_own() {
    let scratch = Scratch::new();
    let shell = scratch.sandboxed_with(&scratch.rules_with_git_pointers());
    let mut restoration = shell.restore(&scratch.path("work")).unwrap();
    let step = write_file(".git/commondir", Expected::Nothing);
    let ended = within_3_seconds(async {
        let taken = restoration.take(&step, b"..\n").await;
        (taken, restoration.finish().await)
    })
    .await;
    // One system refuses the write, and the other can only remove it at the end.
    assert!(
        matches!(
            ended,
            (
                Ok(StepOutcome::LeftAlone(LeftAlone::Refused { .. })),
                Ok(())
            ) | (Ok(StepOutcome::Done), Err(_))
        ),
        "{ended:?}"
    );
    assert!(!scratch.path("work/.git/commondir").exists());
}

#[tokio::test]
async fn a_restore_whose_step_was_dropped_part_way_can_still_be_ended() {
    let scratch = Scratch::new();
    let shell = scratch.sandboxed();
    let mut restoration = shell.restore(&scratch.path("work")).unwrap();
    // More than a pipe holds, so the first try cannot send it all.
    let large = vec![b'x'; 5_000_000];
    let step = write_file("large", Expected::Nothing);
    tokio::select! {
        biased;
        taken = restoration.take(&step, &large) => panic!("the step was not cut off: {taken:?}"),
        () = std::future::ready(()) => {}
    }
    let next = write_file("next", Expected::Nothing);
    let ended = within_3_seconds(async {
        let next = restoration.take(&next, b"x").await;
        (next, restoration.finish().await)
    })
    .await;
    assert!(matches!(ended, (Err(_), Err(_))), "{ended:?}");
    assert!(!scratch.path("work/large").exists());
    assert!(!scratch.path("work/next").exists());
    // Nothing the sandbox blocked is left behind.
    assert!(!scratch.path("work/.git/config").exists());
}
