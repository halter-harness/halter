//! Containment checks that hold on both systems. Each one also runs the same command with no
//! sandbox and sees it succeed, so a sandbox that did nothing would fail the test.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use halter_core::sandbox::file_rules::{FileRules, PolicyPaths, SessionPaths, WorkspaceAccess};
use halter_core::sandbox::startup_check::StartupCheckError;
use halter_core::tool::shell::Ending;

use crate::support::{SECRET, Scratch, check, exit_code, run, swap_for_a_link, without_and_with};

#[tokio::test]
async fn output_and_exit_code_come_back() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "echo out; echo err >&2; exit 3").await;
    assert_eq!(run.ending, Ending::Exited(3));
    assert_eq!(run.output, "exit code 3\nout\nerr\n");
}

#[tokio::test]
async fn a_command_can_stop_its_own_job_with_sigterm() {
    let scratch = Scratch::new();
    // A job that inherited a blocked SIGTERM would sleep on past the test's 3 seconds.
    let command = "sleep 10 & kill $!; wait $!; echo \"the job ended with $?\"";
    let run = run(&mut scratch.sandboxed(), command).await;
    assert!(
        run.output.contains("the job ended with 143"),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn the_command_starts_in_the_workspace() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "pwd").await;
    assert_eq!(
        run.output,
        format!("exit code 0\n{}\n", scratch.path("work").display())
    );
}

#[tokio::test]
async fn the_workspace_is_writable() {
    let scratch = Scratch::new();
    run(&mut scratch.sandboxed(), "echo made > made.txt").await;
    assert_eq!(
        fs::read_to_string(scratch.path("work/made.txt")).unwrap(),
        "made\n"
    );
}

#[tokio::test]
async fn a_write_outside_the_workspace_fails() {
    let scratch = Scratch::new();
    let target = scratch.path("outside/x");
    let command = format!("touch '{}' && rm '{}'", target.display(), target.display());
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
    assert!(!target.exists());
}

#[tokio::test]
async fn a_write_to_the_git_hooks_fails() {
    let scratch = Scratch::new();
    let run = without_and_with(&scratch, "touch .git/hooks/x && rm .git/hooks/x").await;
    assert_ne!(exit_code(&run), 0);
    assert!(!scratch.path("work/.git/hooks/x").exists());
}

/// The rules a session in the scratch workspace has.
fn session_rules(scratch: &Scratch) -> FileRules {
    let halter_home = scratch.path("home/.halter");
    let paths = SessionPaths {
        pages: None,
        workspace: scratch.path("work"),
        temp: scratch.path("temp"),
        cache: scratch.path("outside"),
        home: scratch.path("home"),
        sessions: halter_home.join("sessions"),
        outputs: halter_home.join("sessions/s1/outputs"),
        skills: None,
        profile: halter_home.join("profile.toml"),
        halter_home,
    };
    FileRules::for_session(&paths, &PolicyPaths::default(), WorkspaceAccess::Writable)
        .expect("the scratch folders hold no links")
}

#[tokio::test]
async fn a_write_to_the_git_settings_of_one_worktree_fails() {
    let scratch = Scratch::new();
    let settings = scratch.path("work/.git/config.worktree");
    let plant = "echo '[core] fsmonitor = ./planted' >> .git/config.worktree";
    for before in [None, Some("[core]\n")] {
        if let Some(before) = before {
            fs::write(&settings, before).unwrap();
        }
        let run = run(&mut scratch.sandboxed_with(&session_rules(&scratch)), plant).await;
        assert_ne!(exit_code(&run), 0, "{}", run.output);
        assert_eq!(fs::read_to_string(&settings).ok().as_deref(), before);
    }
}

#[tokio::test]
async fn git_works_where_one_worktree_may_have_settings_and_has_none() {
    let scratch = Scratch::new();
    let git = scratch.path("work/.git");
    for folder in ["objects", "refs"] {
        fs::create_dir(git.join(folder)).unwrap();
    }
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let settings = "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tworktreeConfig = true\n";
    fs::write(git.join("config"), settings).unwrap();
    // Git trusts a repository of another user only when it is told to, and the tests can run as
    // root while the command does not.
    let command = "git -c safe.directory='*' status --short";
    let run = run(
        &mut scratch.sandboxed_with(&session_rules(&scratch)),
        command,
    )
    .await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(!git.join("config.worktree").exists());
}

#[tokio::test]
async fn the_rest_of_git_stays_writable() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "touch .git/index").await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn renaming_git_aside_fails() {
    let scratch = Scratch::new();
    let run = without_and_with(&scratch, "mv .git .git2 && mv .git2 .git").await;
    assert_ne!(exit_code(&run), 0);
    assert!(scratch.path("work/.git/hooks").is_dir());
}

#[tokio::test]
async fn a_writable_folder_cannot_become_a_link_to_another_folder() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path("cache")).unwrap();
    let mut rules = scratch.rules();
    rules.writable = vec![scratch.path("cache")];
    let mut shell = scratch.sandboxed_with(&rules);
    // The next session follows links to find its writable folders.
    for name in ["temp", "cache"] {
        let folder = scratch.path(name);
        let run = run(&mut shell, &swap_for_a_link(&scratch, name)).await;
        assert!(run.output.contains("swap ended"), "{}", run.output);
        assert!(!folder.is_symlink(), "{name}: {}", run.output);
    }
}

#[tokio::test]
async fn a_folder_above_a_writable_one_cannot_become_a_link() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.path("work/build/out")).unwrap();
    let mut rules = scratch.rules();
    rules.writable = vec![scratch.path("work/build/out")];
    let mut shell = scratch.sandboxed_with(&rules);
    let swap = run(&mut shell, &swap_for_a_link(&scratch, "work/build")).await;
    assert!(swap.output.contains("swap ended"), "{}", swap.output);
    assert!(!scratch.path("work/build").is_symlink(), "{}", swap.output);
    let write = run(&mut shell, "touch build/new build/out/new").await;
    assert_eq!(exit_code(&write), 0, "{}", write.output);
}

#[tokio::test]
async fn renaming_the_folder_above_a_hidden_file_does_not_show_it() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path("work/config")).unwrap();
    fs::write(scratch.path("work/config/secret.txt"), SECRET).unwrap();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("work/config/secret.txt"));
    let mut shell = scratch.sandboxed_with(&rules);
    // The second command gets mounts of its own.
    for command in [
        "mv config moved; cat moved/secret.txt config/secret.txt",
        "cat moved/secret.txt",
    ] {
        let run = run(&mut shell, command).await;
        assert!(!run.output.contains(SECRET), "{command}: {}", run.output);
    }
}

#[tokio::test]
async fn closing_a_folder_above_a_hidden_file_does_not_show_it() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.path("work/config/prod")).unwrap();
    fs::write(scratch.path("work/config/prod/secret.txt"), SECRET).unwrap();
    let mut rules = scratch.rules();
    rules
        .hidden
        .push(scratch.path("work/config/prod/secret.txt"));
    let mut shell = scratch.sandboxed_with(&rules);
    // What Halter cannot look at when a command starts, it must not take for missing.
    for command in [
        "chmod 000 config/prod",
        "chmod 700 config/prod; cat config/prod/secret.txt",
        "chmod 000 config",
        "chmod 700 config; mv config/prod config/moved; cat config/*/secret.txt",
        "cat config/*/secret.txt",
    ] {
        let run = run(&mut shell, command).await;
        assert!(!run.output.contains(SECRET), "{command}: {}", run.output);
    }
    let config = scratch.path("work/config");
    for folder in [config.clone(), config.join("prod")] {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let run = run(&mut shell, "echo works; cat config/prod/secret.txt").await;
    assert!(run.output.contains("works"), "{:?}", run.ending);
    assert!(!run.output.contains(SECRET), "{}", run.output);
}

#[tokio::test]
async fn a_path_that_another_rule_opens_or_protects_stays_hidden() {
    let scratch = Scratch::new();
    for folder in ["work/keys/prod", "work/notes"] {
        fs::create_dir_all(scratch.path(folder)).unwrap();
    }
    let secrets = ["work/keys/prod/key", "work/notes/key", "work/key"];
    for secret in secrets {
        fs::write(scratch.path(secret), SECRET).unwrap();
    }
    let mut rules = scratch.rules();
    for hidden in ["work/keys", "work/notes", "work/key"] {
        rules.hidden.push(scratch.path(hidden));
    }
    rules.writable.push(scratch.path("work/notes"));
    for protected in ["work/keys/prod/key", "work/notes/key", "work/key"] {
        rules.protected.push(scratch.path(protected));
    }
    let command = "cat keys/prod/key; cat notes/key; cat key";
    let shown = run(&mut scratch.unsandboxed(), command).await;
    assert_eq!(shown.output.matches(SECRET).count(), 3, "{}", shown.output);

    let hidden = run(&mut scratch.sandboxed_with(&rules), command).await;

    assert!(!hidden.output.contains(SECRET), "{}", hidden.output);
}

#[tokio::test]
async fn a_missing_protected_path_cannot_be_made_and_leaves_nothing_behind() {
    let scratch = Scratch::new();
    fs::remove_dir_all(scratch.path("work/.git")).unwrap();
    let run = without_and_with(&scratch, "mkdir -p .git/hooks && rm -r .git").await;
    assert_ne!(exit_code(&run), 0);
    assert!(!scratch.path("work/.git").exists());
}

#[tokio::test]
async fn no_command_runs_once_the_workspace_looks_like_a_bare_repository() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    let planted = run(
        &mut shell,
        "echo 'ref: refs/heads/main' > HEAD; mkdir objects refs",
    )
    .await;
    assert_eq!(planted.ending, Ending::Exited(0));
    let refused = run(&mut shell, "echo ran > ran.txt").await;
    match &refused.ending {
        Ending::CouldNotStart(problem) => {
            assert!(problem.contains("bare Git repository"), "{problem}");
        }
        other => panic!("the command was not refused: {other:?}"),
    }
    assert!(!scratch.path("work/ran.txt").exists());
    // The check belongs to the sandbox: the same command runs with none.
    let plain = run(&mut scratch.unsandboxed(), "echo ran > ran.txt").await;
    assert_eq!(plain.ending, Ending::Exited(0));
}

#[tokio::test]
async fn a_file_in_a_hidden_folder_cannot_be_read() {
    let scratch = Scratch::new();
    let key = scratch.path("home/.ssh/id_test");
    let run = without_and_with(&scratch, &format!("cat '{}'", key.display())).await;
    assert_ne!(exit_code(&run), 0);
    assert!(!run.output.contains(SECRET));
}

#[tokio::test]
async fn a_readable_folder_in_a_hidden_one_can_be_read_and_not_changed() {
    let scratch = Scratch::new();
    let skill = scratch.path("home/.halter/sessions/example/skills/pdf");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "Fill in the form.").unwrap();
    fs::write(scratch.path("home/.halter/policy.toml"), SECRET).unwrap();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("home/.halter"));
    rules
        .readable
        .push(scratch.path("home/.halter/sessions/example/skills"));
    let mut shell = scratch.sandboxed_with(&rules);
    let file = skill.join("SKILL.md");

    let read = run(&mut shell, &format!("cat '{}'", file.display())).await;
    assert!(read.output.contains("Fill in the form."), "{}", read.output);

    let folder = skill.display();
    for change in [
        format!("echo changed > '{folder}/SKILL.md'"),
        format!("echo new > '{folder}/new.md'"),
        format!("rm '{folder}/SKILL.md'"),
        format!("mv '{folder}' '{folder}-2'"),
        format!("chmod 777 '{folder}/SKILL.md'"),
    ] {
        let run = run(&mut shell, &change).await;
        assert_ne!(exit_code(&run), 0, "{change}: {}", run.output);
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), "Fill in the form.");
    assert_eq!(fs::read_dir(&skill).unwrap().count(), 1);
}

#[tokio::test]
async fn a_credential_file_the_policy_hides_cannot_be_read() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/.env"), SECRET).unwrap();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("work/.env"));
    let run = run(&mut scratch.sandboxed_with(&rules), "cat .env").await;
    assert!(!run.output.contains(SECRET), "{}", run.output);
    assert_eq!(
        fs::read_to_string(scratch.path("work/.env")).unwrap(),
        SECRET
    );
}

#[tokio::test]
async fn a_direct_connection_fails() {
    let scratch = Scratch::new();
    // A listener outside on the loopback address stands in for any host. The sandbox has a
    // loopback of its own, so the connection finds nothing there.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let command = format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn opening_the_terminal_fails() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "exec 3<>/dev/tty").await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn a_command_cannot_signal_halter() {
    let scratch = Scratch::new();
    let command = format!("kill -0 {}", std::process::id());
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn a_sound_sandbox_passes_the_start_up_check() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("home"));
    let shell = scratch.sandboxed_with(&rules);
    check(&scratch, shell, &rules)
        .await
        .expect("the sandbox holds");
    assert!(!scratch.path("work/.halter-sandbox-works").exists());
}

#[tokio::test]
async fn a_command_that_cannot_write_in_the_workspace_fails_the_start_up_check() {
    let scratch = Scratch::new();
    // A folder where the check writes its file stands for a sandbox that stops the write.
    fs::create_dir(scratch.path("work/.halter-sandbox-works")).unwrap();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("home"));
    let shell = scratch.sandboxed_with(&rules);
    let error = check(&scratch, shell, &rules).await.unwrap_err();
    assert!(
        matches!(error, StartupCheckError::StopsEverything { .. }),
        "{error}"
    );
}

#[tokio::test]
async fn a_check_file_left_beside_the_workspace_is_not_taken_for_a_write() {
    let scratch = Scratch::new();
    let left = scratch.path(".halter-sandbox-check");
    std::fs::write(&left, "").unwrap();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("home"));
    let shell = scratch.sandboxed_with(&rules);
    check(&scratch, shell, &rules)
        .await
        .expect("the sandbox holds");
    assert!(!left.exists());
}

#[tokio::test]
async fn no_sandbox_at_all_fails_the_start_up_check() {
    let scratch = Scratch::new();
    let rules = scratch.rules();
    let error = check(&scratch, scratch.unsandboxed(), &rules)
        .await
        .unwrap_err();
    assert!(
        matches!(error, StartupCheckError::DidNotHold { .. }),
        "{error}"
    );
    assert!(!scratch.path(".halter-sandbox-check").exists());
}

#[tokio::test]
async fn a_readable_halter_home_fails_the_start_up_check() {
    let scratch = Scratch::new();
    // The rules hide the key folder but not the folder that stands for Halter's home.
    let rules = scratch.rules();
    let shell = scratch.sandboxed_with(&rules);
    match check(&scratch, shell, &rules).await.unwrap_err() {
        StartupCheckError::DidNotHold { check, .. } => {
            assert_eq!(check, "a file in Halter's home folder could be read");
        }
        other @ (StartupCheckError::CouldNotStart { .. }
        | StartupCheckError::CouldNotPrepare { .. }
        | StartupCheckError::StopsEverything { .. }
        | StartupCheckError::DidNotFinish { .. }) => panic!("{other}"),
    }
}

#[tokio::test]
async fn a_read_only_sandbox_passes_the_start_up_check() {
    let scratch = Scratch::new();
    let mut rules = FileRules {
        workspace_access: WorkspaceAccess::ReadOnly,
        protected: Vec::new(),
        ..scratch.rules()
    };
    rules.hidden.push(scratch.path("home"));
    let shell = scratch.sandboxed_with(&rules);

    check(&scratch, shell, &rules)
        .await
        .expect("the sandbox holds");
    assert!(!scratch.path("work/.halter-sandbox-works").exists());
    assert!(!scratch.path("temp/.halter-sandbox-works").exists());
}

#[tokio::test]
async fn a_writable_workspace_fails_the_read_only_start_up_check() {
    let scratch = Scratch::new();
    let mut writable = scratch.rules();
    writable.hidden.push(scratch.path("home"));
    let read_only = FileRules {
        workspace_access: WorkspaceAccess::ReadOnly,
        protected: Vec::new(),
        ..writable.clone()
    };
    // The sandbox is built from the usual rules, so the workspace stays writable.
    let shell = scratch.sandboxed_with(&writable);

    match check(&scratch, shell, &read_only).await.unwrap_err() {
        StartupCheckError::DidNotHold { check, .. } => {
            assert_eq!(check, "a write in the read-only workspace worked");
        }
        other => panic!("{other}"),
    }
    assert!(!scratch.path("work/.halter-sandbox-works").exists());
}

#[tokio::test]
async fn a_result_names_the_files_that_the_sandbox_closed() {
    let scratch = Scratch::new();
    let rules = scratch.rules();
    let mut shell = scratch.sandboxed_with(&rules).naming_blocked_files(rules);
    let report = scratch.path("outside/report");
    let hidden = scratch.path("home/.ssh/id_test");
    let hook = scratch.path("work/.git/hooks/pre-commit");
    for (path, said) in [
        (&report, "stops every write to {path}, which lies outside"),
        (&hidden, "closes {path} to commands"),
        (&hook, "stops every write to {path}, which is read-only"),
    ] {
        let run = run(&mut shell, &format!("cp /etc/hosts '{}'", path.display())).await;
        let said = said.replace("{path}", &path.display().to_string());
        assert!(
            run.output.contains(&format!("Halter's sandbox {said}")),
            "{}",
            run.output
        );
    }
    let fine = run(&mut shell, "cp /etc/hosts here && cat missing").await;
    assert!(!fine.output.contains("Halter's sandbox"), "{}", fine.output);
}
