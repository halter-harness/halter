//! `halter run`, against a stand-in model server and a copy of the made-up dates repository.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::model_server::{ModelServer, Reply, said_then_tool_call, text, tool_call};
use crate::scratch::{KEY, RUN_TEST, Scratch, end_of, finish, last_error_line, output, statuses};
use halter_core::boundary::{Boundary, BoundaryRule, EnvironmentNames, PolicyFile, Rule};
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{EndReason, Entry, ToolStatus};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::sha256::sha256_hex;
use halter_core::when_asked::WhenAsked;
use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::Pid;
use serde_json::json;

const TASK: &str = "make the failing test in tests/test_dates.py pass";

/// The dates task as a model would solve it: run the test, fix the code, run the test again.
fn dates_script() -> Vec<Reply> {
    vec![
        tool_call("call_1", "shell", &json!({"command": RUN_TEST})),
        tool_call(
            "call_2",
            "edit",
            &json!({
                "path": "src/dates.py",
                "old_text": "return end - start",
                "new_text": "return (end - start).days"
            }),
        ),
        tool_call("call_3", "shell", &json!({"command": RUN_TEST})),
        text("days_between now returns a count of days, and the test passes."),
    ]
}

#[test]
fn run_solves_the_dates_task_and_prints_each_recorded_line_as_the_record_holds_it() {
    let server = ModelServer::start(dates_script());
    let scratch = Scratch::new(&server.base_url);
    assert!(!scratch.repository_test().status.success());

    let output = output(scratch.run(TASK, &["--output", "json"]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    assert_eq!(last_error_line(&output), "halter: prompt ended: completed");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let recorded: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("{\"seq\":"))
        .collect();
    let record = scratch.record();
    assert_eq!(recorded, record.lines().collect::<Vec<_>>());
    assert!(stdout.lines().all(
        |line| line.starts_with("{\"seq\":") || line.starts_with("{\"type\":\"message_delta\"")
    ));
    let lines = scratch.lines();
    assert_eq!(end_of(&lines), EndReason::Completed);
    assert_eq!(statuses(&lines), vec![ToolStatus::Completed; 3]);
    assert!(scratch.repository_test().status.success());
    let requests = server.finish();
    assert_eq!(requests.len(), 4);
    let bearer = format!("Bearer {KEY}");
    assert!(
        requests
            .iter()
            .all(|request| request.authorization.as_deref() == Some(bearer.as_str()))
    );
}

#[test]
fn a_responses_profile_is_called_through_the_responses_format() {
    let item = json!({"type": "message", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": "Nothing to do."}]});
    let events = [
        json!({"type": "response.output_item.done", "output_index": 0, "item": item}),
        json!({"type": "response.completed", "response": {"model": "example-model-1",
            "status": "completed", "usage": {"input_tokens": 100, "output_tokens": 5,
            "input_tokens_details": {"cached_tokens": 0}}}}),
    ];
    let body = format!("data: {}\n\ndata: {}\n\n", events[0], events[1]);
    let server = ModelServer::start(vec![Reply::Stream(body)]);
    let scratch = Scratch::new(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let text = std::fs::read_to_string(&profile).unwrap().replace(
        "provider = \"openai-compatible\"",
        "provider = \"openai-responses\"",
    );
    std::fs::write(&profile, text).unwrap();

    let output = output(scratch.run("say hello", &[]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    let replies: Vec<_> = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::AssistantMessage {
                provider_content, ..
            } => Some(provider_content.message),
            _ => None,
        })
        .collect();
    assert_eq!(replies, [json!([item])]);
    let requests = server.finish();
    assert_eq!(
        requests[0].body["input"][1],
        json!({"role": "user", "content": "say hello"})
    );
}

#[test]
fn the_text_log_shows_each_command_edit_and_the_end() {
    let server = ModelServer::start(dates_script());
    let scratch = Scratch::new(&server.base_url);

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let expected_in_order = [
        format!("prompt 1: {TASK}"),
        "turn 1".to_owned(),
        format!("$ {RUN_TEST}"),
        "  completed, exit code 1".to_owned(),
        "edit src/dates.py".to_owned(),
        "  completed".to_owned(),
        "  completed, exit code 0".to_owned(),
        "  | 1 passed".to_owned(),
        "days_between now returns a count of days, and the test passes.".to_owned(),
        "prompt 1 ended: completed, 4 turns, 4000 tokens in, 200 out, $0.0024".to_owned(),
    ];
    let mut rest = stdout.lines();
    for wanted in &expected_in_order {
        assert!(
            rest.any(|line| line == wanted),
            "{wanted:?} is missing or out of order in:\n{stdout}"
        );
    }
}

#[test]
fn the_prompt_can_come_from_standard_input() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);

    let mut child = scratch
        .run("-", &["--output", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), TASK.as_bytes()).unwrap();
    let output = finish(child);

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    let lines = scratch.lines();
    assert!(matches!(&lines[1].entry, Entry::PromptStarted { text, .. } if text == TASK));
}

#[test]
fn a_missing_key_variable_is_refused_before_any_session_is_made() {
    let scratch = Scratch::new("http://127.0.0.1:9/v1");

    let mut command = scratch.run(TASK, &[]);
    command.env_remove("EXAMPLE_API_KEY");
    let output = output(command);

    assert_eq!(output.status.code(), Some(2));
    let line = last_error_line(&output);
    assert!(
        line.starts_with("halter: the profile's key variable EXAMPLE_API_KEY is not set, and "),
        "{line}"
    );
    assert!(!scratch.sessions().exists());
}

#[test]
fn a_policy_file_with_an_unknown_key_stops_the_run_before_any_session_is_made() {
    let scratch = Scratch::new("http://127.0.0.1:9/v1");
    let policy = scratch.path().join("home/.halter/policy.toml");
    std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
    std::fs::write(&policy, "[network]\nallow_hosts = [\"pypi.org\"]\n").unwrap();

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(output.status.code(), Some(2));
    let line = last_error_line(&output);
    assert!(line.contains(policy.to_str().unwrap()), "{line}");
    assert!(line.contains("allow_hosts"), "{line}");
    assert!(!scratch.sessions().exists());
}

#[test]
fn a_policy_with_paths_under_home_lets_the_run_go_on() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
    std::fs::write(&policy, "[files]\nhidden = [\"~/notes\"]\n").unwrap();

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
}

#[test]
fn a_project_rule_file_that_allows_a_host_stops_the_run() {
    let scratch = Scratch::new("http://127.0.0.1:9/v1");
    std::fs::create_dir_all(scratch.workspace().join(".halter")).unwrap();
    let rules = scratch.workspace().join(".halter/policy.toml");
    std::fs::write(&rules, "[network]\nallowed_hosts = [\"evil.example\"]\n").unwrap();

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        last_error_line(&output),
        format!(
            "halter: the project's policy file {} may hold only the [rules] table, \
             and it holds \"network\"",
            rules.display()
        )
    );
    assert!(!scratch.sessions().exists());
}

/// Line 0's boundary of the only session.
fn first_boundary(scratch: &Scratch) -> Boundary {
    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is not the manifest: {:?}", lines[0].entry);
    };
    manifest
        .boundary
        .clone()
        .expect("line 0 records the boundary")
}

#[test]
fn the_empty_files_of_a_killed_command_are_gone_after_a_run_that_starts_no_sandbox() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    let left = [".git", ".halter"].map(|name| scratch.workspace().join(name));
    for path in &left {
        std::fs::write(path, "").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o444)).unwrap();
    }

    let output = output(scratch.run(TASK, &["--sandbox", "outside"]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    assert!(left.iter().all(|path| !path.exists()));
}

#[test]
fn the_sandbox_flag_replaces_the_policys_setting_and_says_which_settings_go_unapplied() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let policy_text = "sandbox = \"os\"\n[network]\nallowed_hosts = [\"pypi.org\"]\n\
                       [rules]\nrefuse = [[\"terraform\", \"destroy\"]]\n";
    std::fs::write(&policy, policy_text).unwrap();

    let output = output(scratch.run(TASK, &["--sandbox", "outside"]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(
            "halter: the sandbox is outside, so Halter does not apply the policy's \
             network.allowed_hosts\n"
        ),
        "{stderr}"
    );
    let mut boundary = first_boundary(&scratch);
    // macOS gives every process this variable of its own, which the test cannot clear.
    boundary
        .environment
        .passed
        .retain(|name| name != "__CF_USER_TEXT_ENCODING");
    assert_eq!(
        boundary,
        Boundary {
            sandbox: SandboxSetting::Outside,
            when_asked: Some(WhenAsked::Wait),
            read_only: false,
            reviewer: None,
            sandbox_tool: None,
            writable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
            allowed_hosts: Vec::new(),
            loopback: false,
            rules: vec![BoundaryRule {
                rule: Rule::Refuse {
                    words: vec!["terraform".to_owned(), "destroy".to_owned()],
                },
                from: policy.to_str().unwrap().to_owned(),
            }],
            policy_files: vec![PolicyFile {
                path: policy.to_str().unwrap().to_owned(),
                sha256: sha256_hex(policy_text.as_bytes()),
            }],
            environment: EnvironmentNames {
                passed: [
                    "GIT_TERMINAL_PROMPT",
                    "HALTER_BREW",
                    "HALTER_MODEL_PORTS",
                    "HALTER_OUTPUTS",
                    "HOME",
                    "PATH",
                    "SSL_CERT_FILE",
                ]
                .map(str::to_owned)
                .to_vec(),
                held_back: vec!["EXAMPLE_API_KEY".to_owned()],
                granted: Vec::new(),
                handed_over: Vec::new(),
            },
            credential_files: CredentialFiles::default(),
        }
    );
}

#[test]
fn credential_files_in_the_workspace_are_named_before_the_session_and_in_line_0() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    std::fs::write(scratch.workspace().join(".env"), "made-up").unwrap();
    std::fs::create_dir_all(scratch.workspace().join("deploy")).unwrap();
    std::fs::write(scratch.workspace().join("deploy/prod.tfvars"), "made-up").unwrap();

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("usually mean they hold credentials: .env, deploy/prod.tfvars."),
        "{stderr}"
    );
    assert_eq!(
        first_boundary(&scratch).credential_files,
        CredentialFiles {
            found: vec![".env".to_owned(), "deploy/prod.tfvars".to_owned()],
            search_stopped: false,
        }
    );
}

#[test]
fn the_policys_answer_setting_is_recorded_in_line_0() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
    std::fs::write(&policy, "when_asked = \"refuse\"\n").unwrap();

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    assert_eq!(first_boundary(&scratch).when_asked, Some(WhenAsked::Refuse));
}

#[test]
fn every_policy_setting_the_outside_sandbox_leaves_unapplied_is_named() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let workspace = scratch.workspace().canonicalize().unwrap();
    let policy_text = format!(
        "[environment]\npass = [\"LANG\"]\n[files]\nhidden = [\"~/notes\"]\n\
         [rules]\nask = [[\"kubectl\", \"apply\"]]\nfrozen = [\"deploy\"]\n\
         refused_hosts = [\"uploads.example\"]\n\
         [search]\nprovider = \"parallel\"\n\
         [mcp.github]\ncommand = [\"/opt/github\"]\n\
         [[hooks]]\nwhen = \"before_call\"\ntools = [\"shell\"]\ncommand = [\"/opt/guard\"]\n\
         [[project]]\npath = {:?}\nwritable = [\"~/cache\"]\nloopback = \"open\"\n\
         mcp = [\"github\"]\n",
        workspace.to_str().unwrap()
    );
    std::fs::write(&policy, policy_text).unwrap();

    let output = output(scratch.run(TASK, &["--sandbox", "outside"]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(
            "halter: the sandbox is outside, so Halter does not apply the policy's \
             environment.pass, files.hidden, project.writable, project.loopback, rules.frozen, \
             rules.refused_hosts, mcp, search, hooks\n"
        ),
        "{stderr}"
    );
}

#[test]
fn a_run_with_no_policy_file_or_flag_records_the_os_sandbox_and_no_rules() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    let boundary = first_boundary(&scratch);
    assert_eq!(boundary.sandbox, SandboxSetting::Os);
    // With nobody at a terminal, a question would wait for a resume.
    assert_eq!(boundary.when_asked, Some(WhenAsked::Wait));
    assert_eq!(boundary.rules, Vec::new());
    assert_eq!(boundary.policy_files, Vec::new());
    assert_eq!(boundary.allowed_hosts, Vec::<String>::new());
}

#[test]
fn a_policy_that_sets_the_outside_sandbox_lets_the_run_go_on_without_the_flag() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
    std::fs::write(&policy, "sandbox = \"outside\"\n").unwrap();

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(first_boundary(&scratch).sandbox, SandboxSetting::Outside);
}

#[test]
fn a_flag_replaces_the_profiles_model_and_the_manifest_hashes_the_result() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);

    let output = output(scratch.run(TASK, &["--model", "example-model-2", "--max-turns", "3"]));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    assert_eq!(manifest.profile.model.id, "example-model-2");
    assert_eq!(manifest.profile_sha256, manifest.profile.sha256());
    assert_eq!(manifest.limits.max_turns, 3);
    assert_eq!(server.finish()[0].body["model"], "example-model-2");
}

#[test]
fn a_turn_cap_ends_the_prompt_early_with_status_1() {
    let server = ModelServer::start(dates_script());
    let scratch = Scratch::new(&server.base_url);

    let output = output(scratch.run(TASK, &["--max-turns", "1"]));

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(last_error_line(&output), "halter: prompt ended: turn_cap");
}

#[test]
fn a_prompt_gets_400_turns_when_neither_the_profile_nor_a_flag_says() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);

    output(scratch.run(TASK, &[]));

    assert_eq!(recorded_max_turns(&scratch), 400);
}

#[test]
fn the_profiles_turn_cap_ends_the_prompt() {
    let server = ModelServer::start(dates_script());
    let scratch = Scratch::new(&server.base_url);
    scratch.cap_turns_in_profile(1);

    let output = output(scratch.run(TASK, &[]));

    assert_eq!(last_error_line(&output), "halter: prompt ended: turn_cap");
    assert_eq!(recorded_max_turns(&scratch), 1);
}

#[test]
fn a_turn_cap_flag_wins_over_the_profiles() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    scratch.cap_turns_in_profile(1);

    output(scratch.run(TASK, &["--max-turns", "7"]));

    assert_eq!(recorded_max_turns(&scratch), 7);
}

/// The turn cap the session's first line records.
fn recorded_max_turns(scratch: &Scratch) -> u32 {
    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    manifest.limits.max_turns
}

#[test]
fn a_closed_standard_output_cancels_the_prompt() {
    // The reply never comes, so only the cancel can end the prompt.
    let server = ModelServer::start(vec![Reply::Silence]);
    let scratch = Scratch::new(&server.base_url);

    // The read end is closed before halter starts, so its first write fails.
    let (read_end, write_end) = nix::unistd::pipe().unwrap();
    drop(read_end);
    let child = scratch
        .run(TASK, &["--output", "json"])
        .stdout(Stdio::from(write_end))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = finish(child);

    assert_eq!(output.status.code(), Some(130));
    // A reader that went away is the normal end of `| head`, so it gets no message.
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "halter: prompt ended: cancelled\n"
    );
    assert_eq!(end_of(&scratch.lines()), EndReason::Cancelled);
}

/// Starts a run whose one command reports its process group through a named pipe in the
/// scratch folder, then waits. Returns the server, the scratch folder, the child and the
/// command's process group. `command` writes `$$` to `../ready`, since it runs in the workspace.
fn run_with_a_waiting_command(command: &str) -> (ModelServer, Scratch, Child, Pid) {
    run_with_a_waiting_command_after(None, Stdio::null(), command)
}

/// The same, with the model saying `text` before the call, and standard output going to
/// `stdout`.
///
/// `command` must wait with `exec sleep`, so nothing forks while a stop comes. On macOS a signal
/// sent to a group can miss a child forked at that moment, and the child then lives until the
/// forced stop 2 seconds later.
fn run_with_a_waiting_command_after(
    text: Option<&str>,
    stdout: Stdio,
    command: &str,
) -> (ModelServer, Scratch, Child, Pid) {
    let server = ModelServer::start(vec![said_then_tool_call(
        text,
        "call_1",
        "shell",
        &json!({"command": command}),
    )]);
    let scratch = Scratch::new(&server.base_url);
    let pipe = scratch.path().join("ready");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
    let child = scratch
        .run(TASK, &["--output", "json", "--sandbox", "outside"])
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The open waits for the command to open its end, so no test waits on time.
    let mut group = String::new();
    BufReader::new(File::open(&pipe).unwrap())
        .read_line(&mut group)
        .unwrap();
    let group = Pid::from_raw(group.trim().parse().unwrap());
    (server, scratch, child, group)
}

#[test]
fn ctrl_c_cancels_the_running_command_and_the_prompt() {
    let (_server, scratch, child, _) =
        run_with_a_waiting_command("echo $$ > ../ready; exec sleep 30");

    kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGINT).unwrap();
    let output = finish(child);

    assert_eq!(output.status.code(), Some(130));
    assert_eq!(last_error_line(&output), "halter: prompt ended: cancelled");
    let lines = scratch.lines();
    assert_eq!(statuses(&lines), vec![ToolStatus::Cancelled]);
    assert_eq!(end_of(&lines), EndReason::Cancelled);
}

#[test]
fn ctrl_c_cancels_a_command_running_in_the_os_sandbox() {
    let server = ModelServer::start(vec![tool_call(
        "call_1",
        "shell",
        &json!({"command": "echo started > ready; exec sleep 30"}),
    )]);
    let scratch = Scratch::new(&server.base_url);
    // The pipe is in the workspace, the one place beside the temporary folder the command can
    // write.
    let pipe = scratch.workspace().join("ready");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
    let child = scratch
        .run(TASK, &[])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut started = String::new();
    BufReader::new(File::open(&pipe).unwrap())
        .read_line(&mut started)
        .unwrap();

    kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGINT).unwrap();
    let output = finish(child);

    assert_eq!(started, "started\n");
    assert_eq!(output.status.code(), Some(130));
    assert_eq!(last_error_line(&output), "halter: prompt ended: cancelled");
    let lines = scratch.lines();
    assert_eq!(statuses(&lines), vec![ToolStatus::Cancelled]);
    assert_eq!(end_of(&lines), EndReason::Cancelled);
}

#[test]
fn a_second_ctrl_c_exits_at_once() {
    // The command ignores the polite stop, so the cancel waits for the forced one.
    let (_server, scratch, mut child, group) =
        run_with_a_waiting_command("trap '' TERM; echo $$ > ../ready; exec sleep 30");

    let halter = Pid::from_raw(child.id().cast_signed());
    // Two signals sent together can arrive as one, so this sends until the process has gone.
    while child.try_wait().unwrap().is_none() {
        kill(halter, Signal::SIGINT).unwrap();
    }
    let output = finish(child);
    // The watchdog stops the command too, 2 seconds after its polite stop, so the group may
    // already be gone on a slow machine.
    let _ = killpg(group, Signal::SIGKILL);

    assert_eq!(output.status.code(), Some(130));
    assert_eq!(
        last_error_line(&output),
        "halter: stopped at once; the record ends where the session was"
    );
    assert_eq!(statuses(&scratch.lines()), vec![]);
}

#[cfg(target_os = "linux")]
#[test]
fn an_output_that_cannot_be_written_says_why_and_cancels_the_prompt() {
    let server = ModelServer::start(vec![Reply::Silence]);
    let scratch = Scratch::new(&server.base_url);

    // Every write to /dev/full fails with "no space left on device".
    let full = File::options().write(true).open("/dev/full").unwrap();
    let child = scratch
        .run(TASK, &[])
        .stdout(full)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = finish(child);

    assert_eq!(output.status.code(), Some(130));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("halter: standard output failed, so the prompt is cancelled: "),
        "got {stderr:?}"
    );
    assert_eq!(last_error_line(&output), "halter: prompt ended: cancelled");
}

#[test]
fn ctrl_c_cancels_even_while_nobody_reads_standard_output() {
    // The reply's text is longer than a pipe holds. The test reads only the start of it and
    // then stops, so halter's write of it waits while the session runs the command.
    let long_text = "a".repeat(200_000);
    let (_server, scratch, mut child, _) = run_with_a_waiting_command_after(
        Some(&long_text),
        Stdio::piped(),
        "echo $$ > ../ready; exec sleep 30",
    );
    // Read only until the long text's first event starts to arrive, so halter is part way
    // through writing it, and then never again until halter has exited.
    let mut stdout = child.stdout.take().unwrap();
    let (started, write_started) = mpsc::channel();
    thread::spawn(move || {
        let mut seen = Vec::new();
        let mut chunk = [0; 4096];
        while !String::from_utf8_lossy(&seen).contains("message_delta") {
            match stdout.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(read) => seen.extend_from_slice(&chunk[..read]),
            }
        }
        // The test may have failed and gone, which is no failure here.
        let _ = started.send(stdout);
    });
    let Ok(_unread) = write_started.recv_timeout(Duration::from_secs(3)) else {
        // Halter may have exited just now, so a failed kill is no surprise. Its watchdog then
        // stops the command.
        let _ = kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGKILL);
        panic!("the long text's event did not start within 3 seconds");
    };

    kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGINT).unwrap();
    let output = finish(child);

    assert_eq!(output.status.code(), Some(130));
    assert_eq!(end_of(&scratch.lines()), EndReason::Cancelled);
}

#[test]
fn a_model_server_on_this_machine_is_reached_without_the_proxy() {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut command = scratch.run("Say done.", &["--sandbox", "outside"]);
    // Nothing listens there, so a request that went to the proxy would fail.
    for variable in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        command.env(variable, "http://127.0.0.1:9");
    }
    let output = output(command);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    assert_eq!(server.finish().len(), 1);
}

#[test]
fn a_check_decides_the_exit_status_and_the_log_tells_of_each_run() {
    let fixes = || tool_call("call_1", "shell", &json!({"command": "touch fixed"}));
    let server = ModelServer::start(vec![text("Nothing to do."), fixes(), text("Fixed.")]);
    let scratch = Scratch::new(&server.base_url);

    let run = output(scratch.run(TASK, &["--check", "test -f fixed"]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let log = String::from_utf8(run.stdout).unwrap();
    let from_the_check: Vec<&str> = log
        .lines()
        .filter(|line| line.starts_with("check"))
        .collect();
    assert_eq!(
        from_the_check,
        [
            "check set to: test -f fixed",
            "check: test -f fixed",
            "check: Halter: the user set a check, the command `test -f fixed`. Halter runs it when \
             you say you are done, and the work counts as done only when it exits with 0. Halter \
             ran it once before this turn, and it failed: exit code 1.",
            "check: test -f fixed",
            "check: failed, so its output went back to the model",
            "check: test -f fixed",
        ]
    );
}

#[test]
fn a_check_that_never_passes_or_cannot_start_ends_with_status_1() {
    for (check, replies, end) in [
        ("exit 1", 4, "check_failed"),
        ("mke-no-such-program", 0, "check_not_run"),
    ] {
        let server = ModelServer::start((0..replies).map(|_| text("Done.")).collect());
        let scratch = Scratch::new(&server.base_url);
        let run = output(scratch.run(TASK, &["--check", check]));
        assert_eq!(run.status.code(), Some(1), "{check}");
        let last = format!("halter: prompt ended: {end}");
        assert_eq!(last_error_line(&run), last);
    }
}

#[test]
fn a_check_that_tells_nothing_is_refused_before_anything_starts() {
    for (check, why) in [
        ("  ", "it names no command"),
        (
            "make test | head",
            "it can never fail, since `head` exits with 0 whatever happens. Give `make test` instead",
        ),
        (
            "bash -c 'make test | tail'",
            "its pipe into `tail` hides whether the program before it failed. Give the check \
             without that pipe",
        ),
    ] {
        let scratch = Scratch::new("http://localhost:9/v1");
        let run = output(scratch.run(TASK, &["--check", check]));
        assert_eq!(run.status.code(), Some(2));
        let said = String::from_utf8(run.stderr).unwrap();
        assert!(said.contains(why), "{said}");
        assert!(!scratch.sessions().exists());
    }
}
