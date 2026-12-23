//! What the sandbox of a server lets it do, with a server that does whatever the test tells it.
//!
//! Its program is a shell script in the made-up home folder, which runs each line it reads.

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use halter_core::extension_install::ExtensionInstall;
use halter_core::policy::{LocalServer, Policy, PolicyRule, ServerWorkspace, SourcedRule};
use halter_core::proxy::password::ProxyPassword;
use halter_core::sandbox::bubblewrap::{BRIDGE_PORT, Bubblewrap};
use halter_core::sandbox::file_rules::{FileRules, PolicyPaths, SessionPaths, WorkspaceAccess};
use halter_core::sandbox::running_program::{
    END_TIME_LIMIT, ProgramPipes, ProgramSandbox, RunningProgram,
};
use halter_core::sandbox::session_sandbox::{
    SandboxProgram, ServerProgram, ServerSandboxError, SessionSandbox,
};
use halter_core::sandbox::stand_in::StandInLock;
use halter_core::tool::shell::Shell;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};

use crate::host_question::program;
use crate::linux_proxy::{SERVED, local_server};
use crate::support::{
    SECRET, Scratch, clock, environment, exit_code, run, within_3_seconds, write_program,
};

/// The program: it runs each line it reads, in one shell, and says when it is done with it.
const OBEYS: &str = "#!/bin/bash\n\
    while IFS= read -r line; do eval \"$line\" 2>&1; echo \"$?\"; echo 'end of answer'; done\n";

/// The made-up credential the server is given.
const TOKEN_NAME: &str = "EXAMPLE_SERVER_TOKEN";
const TOKEN: &str = "made-up-server-token";

/// The folders of a session with a server whose program lies in the user's home folder.
struct Place {
    scratch: Scratch,
    /// The server's name.
    name: String,
    paths: SessionPaths,
    policy: Policy,
    access: WorkspaceAccess,
}

impl Place {
    fn new() -> Place {
        let scratch = Scratch::new();
        for folder in [
            "work/.git/objects",
            "work/.git/refs",
            "home/server",
            "home/.halter/temp/s1",
            "home/.halter/cache",
        ] {
            fs::create_dir_all(scratch.path(folder)).expect("the scratch folder is writable");
        }
        write_program(&scratch.path("home/server/serve"), OBEYS);
        for (file, text) in [
            ("work/.git/HEAD", "ref: refs/heads/main\n"),
            ("home/server/beside.txt", "beside the program"),
            ("home/diary.txt", "the user's own"),
            ("work/notes.txt", "the project's own\n"),
        ] {
            fs::write(scratch.path(file), text).expect("the scratch folder is writable");
        }
        let paths = SessionPaths {
            workspace: scratch.path("work"),
            temp: scratch.path("home/.halter/temp/s1"),
            cache: scratch.path("home/.halter/cache"),
            home: scratch.path("home"),
            halter_home: scratch.path("home/.halter"),
            sessions: scratch.path("home/.halter/sessions"),
            outputs: scratch.path("home/.halter/sessions/s1/outputs"),
            skills: None,
            profile: scratch.path("home/.halter/profile.toml"),
        };
        Place {
            scratch,
            name: "example".to_owned(),
            paths,
            policy: Policy::default(),
            access: WorkspaceAccess::Writable,
        }
    }

    fn path(&self, inside: &str) -> PathBuf {
        self.scratch.path(inside)
    }

    /// The settings of a server that is given nothing.
    fn settings(&self) -> LocalServer {
        LocalServer {
            command: vec![self.path("home/server/serve").display().to_string()],
            credentials: Vec::new(),
            hosts: Vec::new(),
            workspace: ServerWorkspace::None,
            read: Vec::new(),
        }
    }

    fn sandbox(&self, settings: &LocalServer) -> Result<ProgramSandbox, ServerSandboxError> {
        let session = SessionSandbox::new(
            program(),
            &self.paths,
            &self.policy,
            &[],
            std::env::vars_os(),
            self.access,
        )
        .expect("the session's sandbox can be made");
        let search_path = std::env::var_os("PATH").expect("the tests have a PATH");
        // As with a project's environment switched on.
        let mut folders = vec![self.path("work/bin")];
        folders.extend(std::env::split_paths(&search_path));
        let search_path = std::env::join_paths(folders).expect("no folder has a colon");
        let install_path = session.server_search_path(&search_path);
        let install = ExtensionInstall::read(&settings.command, &settings.read, &install_path)
            .expect("the install can be read");
        let current: Vec<(OsString, OsString)> = vec![
            ("PATH".into(), search_path),
            ("HOME".into(), self.paths.home.clone().into()),
            ("GOPATH".into(), self.path("work/go").into()),
            (TOKEN_NAME.into(), TOKEN.into()),
            ("EXAMPLE_OTHER_TOKEN".into(), "another-made-up-token".into()),
        ];
        session.for_server(
            ServerProgram {
                name: &self.name,
                settings,
                install: &install,
                password: ProxyPassword::new([7; 16]),
            },
            &self.policy,
            current,
        )
    }

    fn start(&self, settings: &LocalServer) -> Server {
        let sandbox = self.sandbox(settings).expect("the sandbox can be made");
        Server::start(&sandbox)
    }

    /// As `start`, with the server's shell in the workspace, where no server starts.
    async fn start_in_workspace(&self, settings: &LocalServer) -> Server {
        let mut server = self.start(settings);
        server.go_to(&self.paths.workspace).await;
        server
    }

    /// Runs `command` as the session's own commands run.
    async fn command(&self, command: &str) -> String {
        let rules = FileRules::for_session(&self.paths, &PolicyPaths::default(), self.access)
            .expect("the scratch folders are in the right places");
        let SandboxProgram::Bubblewrap { program, entry, .. } = program() else {
            unreachable!("these tests run on Linux");
        };
        let lock = StandInLock::new(&self.paths.halter_home, &self.paths.workspace);
        let bubblewrap = Bubblewrap::new(program, entry, &rules).sharing_the_workspace(lock);
        let mut shell = Shell::in_bubblewrap(bubblewrap, environment(), self.scratch.outputs());
        let run = run(&mut shell, command).await;
        exit_code(&run);
        run.output
    }
}

/// A running server and its ends of the pipes.
struct Server {
    running: RunningProgram,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn start(sandbox: &ProgramSandbox) -> Server {
        let (running, ProgramPipes { input, output }) =
            sandbox.start().expect("the sandbox starts");
        Server {
            running,
            input,
            output: BufReader::new(output),
        }
    }

    /// Has the server run `line`, and returns what it printed with the exit code at the end.
    async fn does(&mut self, line: &str) -> String {
        assert!(!line.contains('\n'), "the server reads one line at a time");
        within_3_seconds(async {
            let line = format!("{line}\n");
            self.input
                .write_all(line.as_bytes())
                .await
                .expect("the server reads its input");
            let mut answer = String::new();
            loop {
                let mut line = String::new();
                let read = self.output.read_line(&mut line).await;
                assert_ne!(read.expect("the answer is text"), 0, "it ended: {answer}");
                if line == "end of answer\n" {
                    return answer.trim().to_owned();
                }
                answer.push_str(&line);
            }
        })
        .await
    }

    async fn go_to(&mut self, folder: &Path) {
        assert_eq!(self.does(&format!("cd {}", shown(folder))).await, "0");
    }

    /// Closes the server's input and returns its last words.
    async fn end(self) -> String {
        drop((self.input, self.output));
        within_3_seconds(self.running.end(&clock())).await
    }
}

fn shown(path: &Path) -> String {
    format!("'{}'", path.display())
}

#[tokio::test]
async fn a_server_stays_up_from_one_line_to_the_next_and_ends_when_its_input_closes() {
    let place = Place::new();
    let mut server = place.start(&place.settings());
    assert_eq!(server.does("kept=here").await, "0");
    assert_eq!(server.does("echo $kept").await, "here\n0");
    assert_eq!(server.end().await, "");
    assert!(!place.path("home/.halter/temp/s1.mcp-example").exists());
}

#[tokio::test]
async fn a_server_sees_its_own_install_and_nothing_else_of_the_home_folder_or_the_workspace() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.read = vec![place.path("outside")];
    fs::write(place.path("outside/listed.txt"), "a listed file\n").unwrap();
    let mut server = place.start(&settings);

    let listed = server
        .does(&format!("cat {}", shown(&place.path("outside/listed.txt"))))
        .await;
    assert_eq!(listed, "a listed file\n0");
    for unlisted in [
        "home/diary.txt",
        "home/server/beside.txt",
        "home/.ssh/id_test",
        "work/notes.txt",
    ] {
        let read = server
            .does(&format!("cat {}", shown(&place.path(unlisted))))
            .await;
        assert!(
            read.contains("No such file or directory"),
            "{unlisted}: {read}"
        );
    }
    let home = server
        .does(&format!("ls -A {}", shown(&place.path("home"))))
        .await;
    // Its own temporary folder lies in Halter's home, which shows nothing else.
    assert_eq!(home, ".halter\nserver\n0");
    let top = server.does("ls -A /").await;
    for folder in ["home", "root", "var", "opt", "srv", "mnt"] {
        let holds_the_test = place.path("").starts_with(Path::new("/").join(folder));
        assert!(
            holds_the_test || !top.lines().any(|line| line == folder),
            "{top}"
        );
    }
    let written = server
        .does(&format!("echo > {}", shown(&place.path("home/new"))))
        .await;
    assert!(written.contains("Read-only file system"), "{written}");
    server.end().await;
}

#[tokio::test]
async fn a_program_reached_by_links_starts_and_finds_what_lies_beside_it() {
    let place = Place::new();
    let versions = place.path("home/versions");
    let packages = versions.join("2/node_modules/example");
    fs::create_dir_all(&packages).unwrap();
    write_program(&packages.join("serve"), OBEYS);
    fs::write(versions.join("2/node_modules/package.txt"), "a package\n").unwrap();
    // As version managers do: a link to the program, through a link to the version in use.
    symlink("2", versions.join("current")).unwrap();
    fs::create_dir_all(place.path("home/bin")).unwrap();
    symlink(
        "../versions/current/node_modules/example/serve",
        place.path("home/bin/serve"),
    )
    .unwrap();
    let mut settings = place.settings();
    settings.command = vec![place.path("home/bin/serve").display().to_string()];
    let mut server = place.start(&settings);

    let beside = server
        .does("cat \"$(dirname \"$(realpath \"$0\")\")/../package.txt\"; readlink \"$0\"")
        .await;

    let real = packages.join("serve");
    assert_eq!(beside, format!("a package\n{}\n0", real.display()));
    server.end().await;
}

#[tokio::test]
async fn a_server_that_may_read_the_workspace_cannot_change_it() {
    let mut place = Place::new();
    fs::write(place.path("work/.env"), SECRET).unwrap();
    place.policy.hidden = vec![place.path("work/.env")];
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Read;
    let mut server = place.start_in_workspace(&settings).await;

    assert_eq!(server.does("cat notes.txt").await, "the project's own\n0");
    let written = server.does("echo changed > notes.txt").await;
    assert!(written.contains("Read-only file system"), "{written}");
    let hidden = server.does("cat .env").await;
    assert!(hidden.contains("Permission denied"), "{hidden}");
    server.end().await;
}

#[tokio::test]
async fn a_server_that_may_write_the_workspace_cannot_write_what_runs_outside_the_sandbox() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let mut server = place.start_in_workspace(&settings).await;

    assert_eq!(server.does("echo changed > notes.txt").await, "0");
    for (attempt, path) in [
        (
            "echo x > .git/hooks/pre-commit",
            "work/.git/hooks/pre-commit",
        ),
        ("echo x > .git/commondir", "work/.git/commondir"),
        ("mkdir .halter/new", "work/.halter/new"),
        ("mv .git aside", "work/aside"),
    ] {
        let answer = server.does(attempt).await;
        assert!(!answer.ends_with('0'), "{attempt}: {answer}");
        assert!(!place.path(path).exists(), "{attempt}");
    }
    server.end().await;

    let notes = fs::read_to_string(place.path("work/notes.txt")).unwrap();
    assert_eq!(notes, "changed\n");
    // The empty file that kept the folder from being made is gone with the server.
    assert!(!place.path("work/.halter").exists());
}

#[tokio::test]
async fn a_hidden_file_saved_as_a_new_file_or_made_later_is_told_of() {
    let mut place = Place::new();
    fs::write(place.path("work/.env"), SECRET).unwrap();
    let later = place.path("work/later.env");
    place.policy.hidden = vec![place.path("work/.env"), later.clone()];
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Read;
    let sandbox = place.sandbox(&settings).unwrap();
    let mut server = Server::start(&sandbox);
    assert_eq!(server.does("true").await, "0");
    assert_eq!(server.running.first_opened_path(), None);

    // As many editors save.
    fs::write(place.path("work/.env.new"), SECRET).unwrap();
    fs::rename(place.path("work/.env.new"), place.path("work/.env")).unwrap();
    assert_eq!(
        server.running.first_opened_path(),
        Some(place.path("work/.env").as_path())
    );
    server.end().await;

    let mut server = Server::start(&sandbox);
    server.go_to(&place.paths.workspace).await;
    let hidden = server.does("cat .env").await;
    assert!(hidden.contains("Permission denied"), "{hidden}");
    assert_eq!(server.running.first_opened_path(), None);
    fs::write(&later, SECRET).unwrap();
    assert_eq!(server.running.first_opened_path(), Some(later.as_path()));
    server.end().await;
}

#[tokio::test]
async fn a_protected_file_that_the_user_replaced_is_told_of() {
    let mut place = Place::new();
    place.policy.rules = vec![SourcedRule {
        rule: PolicyRule::Frozen("notes.txt".into()),
        from: place.path("home/.halter/policy.toml"),
    }];
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let mut server = place.start_in_workspace(&settings).await;
    let written = server.does("echo changed > notes.txt").await;
    assert!(written.contains("Read-only file system"), "{written}");
    assert_eq!(server.running.first_opened_path(), None);

    fs::write(place.path("work/new"), "the user's\n").unwrap();
    fs::rename(place.path("work/new"), place.path("work/notes.txt")).unwrap();
    assert_eq!(
        server.running.first_opened_path(),
        Some(place.path("work/notes.txt").as_path())
    );
    server.end().await;
}

#[tokio::test]
async fn no_server_may_write_a_workspace_that_has_no_repository() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let sandbox = place.sandbox(&settings).unwrap();
    // Git passes over a folder like this, and would take the workspace itself for a repository.
    fs::remove_file(place.path("work/.git/HEAD")).unwrap();
    for refused in [
        sandbox.start().err().expect("the repository is gone"),
        place.sandbox(&settings).err().unwrap().to_string(),
    ] {
        assert!(refused.contains("run git init there"), "{refused}");
    }
    settings.workspace = ServerWorkspace::Read;
    let server = place.start(&settings);
    server.end().await;
    // As in a linked worktree.
    fs::remove_dir_all(place.path("work/.git")).unwrap();
    fs::write(place.path("work/.git"), "gitdir: /made-up\n").unwrap();
    settings.workspace = ServerWorkspace::Write;
    let server = place.start(&settings);
    server.end().await;
}

#[tokio::test]
async fn a_server_runs_nothing_that_a_command_left_in_the_workspace() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Read;
    place
        .command("mkdir bin; printf '#!/bin/sh\necho planted\n' | tee bin/cat serve.py; chmod +x bin/cat")
        .await;
    let mut server = place.start(&settings);
    // Python and others load code from the folder they start in.
    assert_eq!(server.does("ls -A").await, "0");
    assert_eq!(server.does("echo here | cat").await, "here\n0");
    let environment = server.does("env").await;
    for named in ["work/bin", "work/go"] {
        assert!(!environment.contains(named), "{environment}");
    }
    server.end().await;
}

#[tokio::test]
async fn a_running_server_that_cannot_write_the_workspace_leaves_nothing_of_a_command_there() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Read;
    let mut server = place.start_in_workspace(&settings).await;
    assert_eq!(server.does("true").await, "0");
    // The command keeps the folder from being made with an empty file, which goes with it.
    let there = place.command("ls -A .halter").await;
    assert!(there.contains("exit code 0"), "{there}");
    assert!(!place.path("work/.halter").exists());
    server.end().await;
}

#[tokio::test]
async fn a_command_that_ends_opens_nothing_to_a_server_that_may_write_the_workspace() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let mut server = place.start_in_workspace(&settings).await;
    assert_eq!(server.does("true").await, "0");
    // Both keep the folder from being made with the same empty file.
    place.command("true").await;
    assert_eq!(server.running.first_opened_path(), None);
    let made = server.does("rm -f .halter; mkdir .halter").await;
    assert!(made.contains("File exists"), "{made}");
    server.end().await;
    assert!(!place.path("work/.halter").exists());
}

#[tokio::test]
async fn a_read_only_session_lets_no_server_write_the_workspace() {
    let mut place = Place::new();
    place.access = WorkspaceAccess::ReadOnly;
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let mut server = place.start_in_workspace(&settings).await;
    let written = server.does("echo changed > notes.txt").await;
    assert!(written.contains("Read-only file system"), "{written}");
    server.end().await;
}

/// A line that asks for `url` as any program would, by the variables the server gets.
fn fetch(url: &str) -> String {
    format!("curl -sS {url}")
}

#[tokio::test]
async fn a_server_reaches_its_own_hosts_and_no_other() {
    let (listed, _listed) = local_server().await;
    let (unlisted, _unlisted) = local_server().await;
    let mut place = Place::new();
    // What commands may reach does not count for the server.
    place.policy.allowed_hosts = vec![unlisted.to_string()];
    let mut settings = place.settings();
    settings.hosts = vec![listed.to_string()];
    let mut server = place.start(&settings);

    let reached = server.does(&fetch(&format!("http://{listed}/"))).await;
    assert!(reached.contains(SERVED), "{reached}");
    let refused = server.does(&fetch(&format!("http://{unlisted}/"))).await;
    assert!(refused.contains("Halter's proxy refused"), "{refused}");
    let direct = format!("curl -sS --noproxy '*' http://{listed}/");
    let direct = server.does(&direct).await;
    assert!(!direct.contains(SERVED), "{direct}");
    server.end().await;
}

#[tokio::test]
async fn two_servers_of_one_session_each_have_a_way_out_of_their_own() {
    let (one, _one) = local_server().await;
    let (other, _other) = local_server().await;
    let mut place = Place::new();
    let mut settings = place.settings();
    settings.hosts = vec![one.to_string()];
    let mut first = place.start(&settings);
    // Longer than the path of a socket may be.
    place.name = "long".repeat(30);
    settings.hosts = vec![other.to_string()];
    let mut second = place.start(&settings);
    for (server, reached, refused) in [(&mut first, one, other), (&mut second, other, one)] {
        let answer = server.does(&fetch(&format!("http://{reached}/"))).await;
        assert!(answer.contains(SERVED), "{answer}");
        let answer = server.does(&fetch(&format!("http://{refused}/"))).await;
        assert!(answer.contains("Halter's proxy refused"), "{answer}");
    }
    first.end().await;
    second.end().await;
}

#[tokio::test]
async fn a_host_the_policy_refuses_stays_refused_to_a_server_that_lists_it() {
    let (listed, _listed) = local_server().await;
    let mut place = Place::new();
    place.policy.rules = vec![SourcedRule {
        rule: PolicyRule::RefusedHost(listed.to_string()),
        from: place.path("home/.halter/policy.toml"),
    }];
    let mut settings = place.settings();
    settings.hosts = vec![listed.to_string()];
    let mut server = place.start(&settings);
    let refused = server.does(&fetch(&format!("http://{listed}/"))).await;
    assert!(refused.contains("the policy refuses it"), "{refused}");
    server.end().await;
}

#[tokio::test]
async fn a_server_with_no_hosts_has_no_way_out() {
    let mut place = Place::new();
    place.policy.allowed_hosts = vec!["example.com".to_owned()];
    let mut server = place.start(&place.settings());
    let proxies = server.does("env | grep -i _proxy").await;
    assert_eq!(proxies, "1");
    let line = format!("exec 3<>/dev/tcp/127.0.0.1/{BRIDGE_PORT}");
    let connected = server.does(&format!("({line})")).await;
    assert!(connected.contains("Connection refused"), "{connected}");
    server.end().await;
}

#[tokio::test]
async fn the_servers_proxy_takes_no_request_without_its_password() {
    let (listed, _listed) = local_server().await;
    let place = Place::new();
    let mut settings = place.settings();
    settings.hosts = vec![listed.to_string()];
    let mut server = place.start(&settings);
    let line = format!(
        "curl -sS --noproxy '' --proxy http://127.0.0.1:{BRIDGE_PORT} -w '%{{http_code}}' \
         http://{listed}/"
    );
    let refused = server.does(&line).await;
    assert!(refused.contains("407"), "{refused}");
    assert!(!refused.contains(SERVED), "{refused}");
    server.end().await;
}

#[tokio::test]
async fn a_server_gets_its_own_credential_and_no_command_can_see_it_or_use_its_proxy() {
    let (listed, _listed) = local_server().await;
    let place = Place::new();
    let mut settings = place.settings();
    settings.credentials = vec![TOKEN_NAME.to_owned()];
    settings.hosts = vec![listed.to_string()];
    let mut server = place.start(&settings);

    assert_eq!(
        server.does(&format!("echo ${TOKEN_NAME}")).await,
        format!("{TOKEN}\n0")
    );
    assert_eq!(server.does("env | grep OTHER_TOKEN").await, "1");
    let anywhere = place
        .command("cat /proc/[0-9]*/environ /proc/[0-9]*/cmdline | tr '\\0' '\\n'; env")
        .await;
    assert!(!anywhere.contains(TOKEN), "{anywhere}");
    let folder = shown(&place.path("home/.halter/temp"));
    let beside = place.command(&format!("ls -A {folder}")).await;
    assert!(!beside.contains("mcp-example"), "{beside}");
    let through = place
        .command(&format!(
            "curl -sS --noproxy '' --proxy http://127.0.0.1:{BRIDGE_PORT} http://{listed}/"
        ))
        .await;
    assert!(!through.contains(SERVED), "{through}");
    server.end().await;
}

#[tokio::test]
async fn a_credential_is_on_no_command_line_of_the_machine() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.credentials = vec![TOKEN_NAME.to_owned()];
    let mut server = place.start(&settings);
    assert_eq!(server.does("true").await, "0");
    for process in fs::read_dir("/proc").unwrap() {
        let Ok(line) = fs::read(process.unwrap().path().join("cmdline")) else {
            continue;
        };
        let line = String::from_utf8_lossy(&line);
        assert!(!line.contains(TOKEN), "{line}");
    }
    server.end().await;
}

#[tokio::test]
async fn a_credential_that_is_not_set_is_named() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.credentials = vec!["EXAMPLE_UNSET_TOKEN".to_owned()];
    let error = place.sandbox(&settings).err().expect("it is not set");
    assert!(error.to_string().contains("EXAMPLE_UNSET_TOKEN"), "{error}");
}

#[tokio::test]
async fn a_server_that_goes_on_after_its_input_closed_is_killed_with_all_it_started() {
    let place = Place::new();
    let mut server = place.start(&place.settings());
    // Both hold the output open, and neither ends with its parent.
    let line = "trap '' TERM HUP; setsid sleep 60 & while :; do read -t 60 <> <(:); done";
    server
        .input
        .write_all(format!("echo ready; {line}\n").as_bytes())
        .await
        .unwrap();
    let mut ready = String::new();
    within_3_seconds(server.output.read_line(&mut ready))
        .await
        .unwrap();
    let Server {
        running,
        input,
        mut output,
    } = server;
    drop(input);
    let clock = clock();
    within_3_seconds(async {
        tokio::join!(
            running.end(&clock),
            clock.advance_through_sleep(END_TIME_LIMIT)
        )
    })
    .await;
    let mut rest = String::new();
    within_3_seconds(output.read_to_string(&mut rest))
        .await
        .expect("the output closes once nothing holds it");
}

#[tokio::test]
async fn the_last_words_of_a_server_say_why_it_ended() {
    let place = Place::new();
    let serve = place.path("home/server/serve");
    write_program(
        &serve,
        "#!/bin/bash\nyes 'a line of its log' | head -c 300000 >&2\n\
         echo 'cannot find the package example' >&2\nexit 3\n",
    );
    let said = place.start(&place.settings()).end().await;
    assert!(said.contains("cannot find the package example"), "{said}");
    assert!(said.ends_with("ended with exit status: 3"), "{said}");
    assert!((3000..=4 * 1024).contains(&said.len()), "{}", said.len());
}

#[tokio::test]
async fn a_program_that_cannot_start_says_so() {
    let place = Place::new();
    write_program(&place.path("home/server/serve"), "#!/no/such/shell\n");
    // Reading the install would fail for the missing interpreter, so it is swapped after.
    let settings = place.settings();
    write_program(&place.path("home/server/serve"), OBEYS);
    let sandbox = place.sandbox(&settings).unwrap();
    write_program(&place.path("home/server/serve"), "#!/no/such/shell\n");
    let said = Server::start(&sandbox).end().await;
    assert!(said.contains("cannot start"), "{said}");
}

#[tokio::test]
async fn a_server_that_is_started_again_finds_nothing_of_the_first() {
    let place = Place::new();
    let sandbox = place.sandbox(&place.settings()).unwrap();
    let mut first = Server::start(&sandbox);
    assert_eq!(
        first.does("echo left > /tmp/left; ls -A /tmp").await,
        "left\n0"
    );
    // Dropped as when a session is stopped part way, so nothing tidies up.
    drop(first);
    let mut second = Server::start(&sandbox);
    assert_eq!(second.does("ls -A \"$TMPDIR\"").await, "0");
    // As Go leaves each folder it downloads, so nothing in it can be removed.
    let left = "mkdir -p /tmp/a/b && echo left > /tmp/a/b/c && chmod 555 /tmp/a/b /tmp/a";
    assert_eq!(second.does(left).await, "0");
    drop(second);
    let mut third = Server::start(&sandbox);
    assert_eq!(third.does("ls -A \"$TMPDIR\"").await, "0");
    assert_eq!(third.does(left).await, "0");
    third.end().await;
    assert!(!place.path("home/.halter/temp/s1.mcp-example").exists());
}

/// Names the folder of a test that plays a Halter with a running server, until it is killed.
const PLAYS_HALTER: &str = "HALTER_TEST_PLAYS_HALTER";

#[tokio::test]
async fn a_server_is_gone_once_halter_is_killed() {
    if let Some(pipe) = std::env::var_os(PLAYS_HALTER) {
        let place = Place::new();
        let mut settings = place.settings();
        settings.workspace = ServerWorkspace::Write;
        let held = place.path("work/held");
        fs::hard_link(Path::new(&pipe), &held).unwrap();
        let mut server = place.start(&settings);
        server.go_to(&place.paths.workspace).await;
        // The first process of a session of its own holds the pipe as well as the server.
        server
            .does("exec 3> held; setsid sleep 60 & echo ready >&3")
            .await;
        std::future::pending::<()>().await;
    }
    let scratch = Scratch::new();
    let pipe = scratch.path("outside/held");
    let made = Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let test = "server::a_server_is_gone_once_halter_is_killed";
    let mut halter = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(PLAYS_HALTER, &pipe)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let (ready, is_ready) = tokio::sync::oneshot::channel();
    let (gone, is_gone) = tokio::sync::oneshot::channel();
    // A thread of its own, since a test that failed would wait for one of the runtime's.
    std::thread::spawn(move || {
        let mut held = fs::File::open(pipe).unwrap();
        let mut said = [0; 6];
        held.read_exact(&mut said).unwrap();
        ready.send(()).unwrap();
        held.read_to_end(&mut Vec::new()).unwrap();
        gone.send(()).unwrap();
    });
    within_3_seconds(is_ready).await.unwrap();
    halter.kill().unwrap();
    halter.wait().unwrap();
    within_3_seconds(is_gone).await.unwrap();
}
