//! What the sandbox of a server lets it do, with a server that does whatever the test tells it.
//!
//! Its program is a shell script in the made-up home folder, which runs each line it reads.

use std::ffi::{OsStr, OsString};
use std::fs::{self, Permissions};
use std::io::{BufRead, Read};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use halter_core::extension_install::ExtensionInstall;
use halter_core::policy::{LocalServer, Policy, PolicyRule, ServerWorkspace, SourcedRule};
use halter_core::proxy::password::ProxyPassword;
use halter_core::sandbox::file_rules::{FileRules, PolicyPaths, SessionPaths, WorkspaceAccess};
use halter_core::sandbox::running_program::{
    END_TIME_LIMIT, ProgramPipes, ProgramSandbox, RunningProgram,
};
use halter_core::sandbox::session_sandbox::{
    SandboxProgram, ServerProgram, ServerSandboxError, SessionSandbox,
};
use halter_core::tool::shell::Shell;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};

#[cfg(target_os = "linux")]
use halter_core::sandbox::{bubblewrap::Bubblewrap, stand_in::StandInLock};

use crate::host_question::program;
use crate::local_server::{SERVED, local_server};
use crate::support::{SECRET, Scratch, clock, exit_code, run, within_3_seconds, write_program};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

/// The program: it runs each line it reads, in one shell, and says when it is done with it.
const OBEYS: &str = "#!/bin/bash\n\
    while IFS= read -r line; do eval \"$line\" 2>&1; echo \"$?\"; echo 'end of answer'; done\n";

/// What a program says of a file that its sandbox does not show it.
#[cfg(target_os = "linux")]
pub(crate) const NOT_SEEN: &str = "No such file or directory";
#[cfg(target_os = "macos")]
pub(crate) const NOT_SEEN: &str = "Operation not permitted";

/// What it says of a hidden file in a folder that it sees.
#[cfg(target_os = "linux")]
const HIDDEN: &str = "Permission denied";
#[cfg(target_os = "macos")]
const HIDDEN: &str = NOT_SEEN;

/// What it says when it writes where it may not.
#[cfg(target_os = "linux")]
pub(crate) const NOT_WRITTEN: &str = "Read-only file system";
#[cfg(target_os = "macos")]
pub(crate) const NOT_WRITTEN: &str = NOT_SEEN;

/// The made-up credential the server is given.
const TOKEN_NAME: &str = "EXAMPLE_SERVER_TOKEN";
const TOKEN: &str = "made-up-server-token";

/// The folders of a session with a server whose program lies in the user's home folder.
pub(crate) struct Place {
    pub(crate) scratch: Scratch,
    /// The server's name.
    name: String,
    pub(crate) paths: SessionPaths,
    pub(crate) policy: Policy,
    access: WorkspaceAccess,
    /// The value of the credential `TOKEN_NAME`.
    token: &'static str,
    /// What makes the sandboxes.
    pub(crate) program: SandboxProgram,
}

impl Place {
    pub(crate) fn new() -> Place {
        Place::in_scratch(Scratch::new())
    }

    pub(crate) fn in_scratch(scratch: Scratch) -> Place {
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
            apple_folders: None,
        };
        Place {
            scratch,
            name: "example".to_owned(),
            paths,
            policy: Policy::default(),
            access: WorkspaceAccess::Writable,
            token: TOKEN,
            program: program(),
        }
    }

    pub(crate) fn path(&self, inside: &str) -> PathBuf {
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

    /// The sandbox of a session that finds its programs by `search_path`.
    pub(crate) fn session(&self, search_path: &OsStr) -> SessionSandbox {
        SessionSandbox::new(
            self.program.clone(),
            &self.paths,
            &self.policy,
            &[],
            [("PATH".into(), search_path.to_owned())],
            self.access,
        )
        .expect("the session's sandbox can be made")
    }

    /// The `PATH` of these tests with a project's environment switched on.
    pub(crate) fn search_path(&self) -> OsString {
        let search_path = std::env::var_os("PATH").expect("the tests have a PATH");
        let mut folders = vec![self.path("work/bin")];
        folders.extend(std::env::split_paths(&search_path));
        std::env::join_paths(folders).expect("no folder has a colon")
    }

    /// Halter's own environment.
    pub(crate) fn environment(&self) -> Vec<(OsString, OsString)> {
        vec![
            ("PATH".into(), self.search_path()),
            ("HOME".into(), self.paths.home.clone().into()),
            ("GOPATH".into(), self.path("work/go").into()),
            (TOKEN_NAME.into(), self.token.into()),
            ("EXAMPLE_OTHER_TOKEN".into(), "another-made-up-token".into()),
        ]
    }

    fn sandbox(&self, settings: &LocalServer) -> Result<ProgramSandbox, ServerSandboxError> {
        let search_path = self.search_path();
        let session = self.session(&search_path);
        let install_path = session.server_search_path(&search_path, &self.policy, &self.name);
        let install = ExtensionInstall::read(&settings.command, &settings.read, &install_path)
            .expect("the install can be read");
        session.for_server(
            ServerProgram {
                name: &self.name,
                settings,
                install: &install,
                password: ProxyPassword::new([7; 16]),
            },
            &self.policy,
            self.environment(),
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

    /// The session's shell for its commands.
    #[cfg(target_os = "linux")]
    fn shell(&self, rules: &FileRules) -> Shell {
        let SandboxProgram::Bubblewrap { program, entry, .. } = program() else {
            unreachable!("this is Linux");
        };
        let lock = StandInLock::new(&self.paths.halter_home, &self.paths.workspace);
        let bubblewrap = Bubblewrap::new(program, entry, rules).sharing_the_workspace(lock);
        Shell::in_bubblewrap(
            bubblewrap,
            crate::support::environment(),
            self.scratch.outputs(),
        )
    }

    #[cfg(target_os = "macos")]
    fn shell(&self, rules: &FileRules) -> Shell {
        self.scratch.sandboxed_with(rules)
    }

    /// Runs `command` as the session's own commands run.
    async fn command(&self, command: &str) -> String {
        let rules = FileRules::for_session(&self.paths, &PolicyPaths::default(), self.access)
            .expect("the scratch folders are in the right places");
        let mut shell = self.shell(&rules);
        let run = run(&mut shell, command).await;
        exit_code(&run);
        run.output
    }
}

/// A line of bash that starts `program` in a session of its own, where no signal to the server's
/// process group reaches it.
pub(crate) fn in_its_own_session(program: &str) -> String {
    format!("perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV' {program}")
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

/// Waits until no process of a server holds its `output` any more, which is until each that was
/// given it is gone. A process that was killed is not gone at once.
async fn nothing_holds(mut output: BufReader<ChildStdout>) {
    let mut rest = String::new();
    within_3_seconds(output.read_to_string(&mut rest))
        .await
        .expect("the output is text");
}

fn shown(path: &Path) -> String {
    format!("'{}'", path.display())
}

#[tokio::test]
async fn a_program_in_the_workspace_does_not_answer_the_start_up_check() {
    let place = Place::new();
    fs::create_dir_all(place.path("work/bin")).unwrap();
    write_program(&place.path("work/bin/bash"), "#!/bin/sh\nexit 7\n");
    let session = place.session(&place.search_path());
    within_3_seconds(session.check(&clock())).await.unwrap();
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
        assert!(read.contains(NOT_SEEN), "{unlisted}: {read}");
    }
    let written = server
        .does(&format!("echo > {}", shown(&place.path("home/new"))))
        .await;
    assert!(written.contains(NOT_WRITTEN), "{written}");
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
        .does("cat \"$(dirname \"$(realpath \"$0\")\")/../package.txt\"; realpath \"$0\"")
        .await;

    let real = packages.join("serve");
    assert_eq!(beside, format!("a package\n{}\n0", real.display()));
    server.end().await;
}

fn write_module(file: &Path) {
    let folder = file.parent().expect("a file lies in a folder");
    fs::create_dir_all(folder).expect("the scratch folder is writable");
    fs::write(file, "a module\n").expect("the scratch folder is writable");
}

#[tokio::test]
async fn a_python_sees_its_library_without_the_packages_its_environment_passes_over() {
    let place = Place::new();
    let library = place.path("home/python/lib/python3.13");
    for file in ["os.py", "site-packages/shared.py"] {
        write_module(&library.join(file));
    }
    for folder in ["home/python/bin", "home/tool/bin"] {
        fs::create_dir_all(place.path(folder)).unwrap();
    }
    write_program(&place.path("home/python/bin/python3.13"), OBEYS);
    let settings = "include-system-site-packages = false\n";
    fs::write(place.path("home/tool/pyvenv.cfg"), settings).unwrap();
    let python = place.path("home/tool/bin/python");
    symlink("../../python/bin/python3.13", &python).unwrap();
    let mut settings = place.settings();
    settings.command = vec![python.display().to_string()];
    let mut server = place.start(&settings);

    let module = server
        .does(&format!("cat {}", shown(&library.join("os.py"))))
        .await;
    assert_eq!(module, "a module\n0");
    let shared = library.join("site-packages/shared.py");
    let shared = server.does(&format!("cat {}", shown(&shared))).await;
    assert!(
        shared.contains("shared.py") && !shared.ends_with("\n0"),
        "{shared}"
    );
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
    assert!(written.contains(NOT_WRITTEN), "{written}");
    let hidden = server.does("cat .env").await;
    assert!(hidden.contains(HIDDEN), "{hidden}");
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
async fn a_read_only_session_lets_no_server_write_the_workspace() {
    let mut place = Place::new();
    place.access = WorkspaceAccess::ReadOnly;
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let mut server = place.start_in_workspace(&settings).await;
    let written = server.does("echo changed > notes.txt").await;
    assert!(written.contains(NOT_WRITTEN), "{written}");
    server.end().await;
}

/// The port of the server's proxy, from the address of it that the server got.
async fn proxy_port(server: &mut Server) -> String {
    let answer = server.does("echo ${HTTP_PROXY##*:}").await;
    let (port, _) = answer.split_once('\n').expect("the exit code comes last");
    port.to_owned()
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
    let (listed, _listed) = local_server().await;
    let mut place = Place::new();
    place.policy.allowed_hosts = vec![listed.to_string()];
    let mut server = place.start(&place.settings());
    let proxies = server.does("env | grep -i _proxy").await;
    assert_eq!(proxies, "1");
    let direct = server.does(&fetch(&format!("http://{listed}/"))).await;
    assert!(!direct.contains(SERVED), "{direct}");
    server.end().await;
}

#[tokio::test]
async fn the_servers_proxy_takes_no_request_without_its_password() {
    let (listed, _listed) = local_server().await;
    let place = Place::new();
    let mut settings = place.settings();
    settings.hosts = vec![listed.to_string()];
    let mut server = place.start(&settings);
    let port = proxy_port(&mut server).await;
    let line = format!(
        "curl -sS --noproxy '' --proxy http://127.0.0.1:{port} -w '%{{http_code}}' \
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
        .command("cat /proc/[0-9]*/environ /proc/[0-9]*/cmdline | tr '\\0' '\\n'; ps axeww; env")
        .await;
    assert!(!anywhere.contains(TOKEN), "{anywhere}");
    let folder = shown(&place.path("home/.halter/temp"));
    let beside = place.command(&format!("ls -A {folder}")).await;
    assert!(!beside.contains("mcp-example"), "{beside}");
    let port = proxy_port(&mut server).await;
    let through = place
        .command(&format!(
            "curl -sS --noproxy '' --proxy http://127.0.0.1:{port} http://{listed}/"
        ))
        .await;
    assert!(!through.contains(SERVED), "{through}");
    server.end().await;
}

#[tokio::test]
async fn the_secrets_of_a_server_are_hidden_in_what_it_wrote() {
    let (listed, _listed) = local_server().await;
    let place = Place::new();
    let mut settings = place.settings();
    settings.credentials = vec![TOKEN_NAME.to_owned()];
    settings.hosts = vec![listed.to_string()];
    let mut server = place.start(&settings);
    let line = format!(
        "echo ${TOKEN_NAME} $HTTP_PROXY; curl -sv http://{listed}/ 2>&1 | grep -i 'authorization: basic'"
    );
    let written = server.does(&line).await;
    let password = "07".repeat(16);
    let in_header = "aGFsdGVyOjA3";
    for secret in [TOKEN, &password, in_header] {
        assert!(written.contains(secret), "{written}");
    }

    let hidden = server.running.hide_secrets(written.as_bytes());
    let hidden = String::from_utf8(hidden).unwrap();
    for secret in [TOKEN, &password, in_header] {
        assert!(!hidden.contains(secret), "{hidden}");
    }
    assert!(hidden.contains(&format!("[{TOKEN_NAME}]")), "{hidden}");
    assert!(hidden.contains("[proxy password]"), "{hidden}");
    let image = [b"\x89PNG\xff".as_slice(), TOKEN.as_bytes(), b"\xfe"].concat();
    let expected = [b"\x89PNG\xff[".as_slice(), TOKEN_NAME.as_bytes(), b"]\xfe"].concat();
    assert_eq!(server.running.hide_secrets(&image), expected);
    server.running.take_network_use();
    server
        .does(&fetch(&format!("http://{TOKEN}.example/")))
        .await;
    let used = server.running.take_network_use();
    let refused: Vec<_> = used.refused.iter().map(|refused| &refused.host).collect();
    assert_eq!(refused, [&format!("[{TOKEN_NAME}].example")]);
    server.end().await;
}

#[tokio::test]
async fn a_credential_is_on_no_command_line_of_the_machine() {
    let mut place = Place::new();
    // Other tests put theirs on a command line, as a word to look for or in a host's name.
    place.token = "a-token-for-no-command-line";
    let mut settings = place.settings();
    settings.credentials = vec![TOKEN_NAME.to_owned()];
    let mut server = place.start(&settings);
    let given = server.does(&format!("echo ${TOKEN_NAME}")).await;
    assert_eq!(given, format!("{}\n0", place.token));
    let listed = Command::new("ps").args(["axww", "-o", "args="]).output();
    let listed = String::from_utf8_lossy(&listed.unwrap().stdout).into_owned();
    assert!(listed.contains("program-entry"));
    // Only these lines, since the rest names what else runs on the machine.
    let told: Vec<_> = listed
        .lines()
        .filter(|line| line.contains(place.token))
        .collect();
    assert!(told.is_empty(), "{told:?}");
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
    let apart = in_its_own_session("sleep 60");
    let line = format!("trap '' TERM HUP; {apart} & while :; do sleep 60; done");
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
        output,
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
    nothing_holds(output).await;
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
async fn the_last_words_of_a_server_hold_no_part_of_its_credential() {
    let place = Place::new();
    let script = format!(
        "#!/bin/bash\nfor i in {{1..600}}; do printf %s \"${TOKEN_NAME}\"; done >&2\nexit 3\n"
    );
    write_program(&place.path("home/server/serve"), &script);
    let mut settings = place.settings();
    settings.credentials = vec![TOKEN_NAME.to_owned()];
    let said = place.start(&settings).end().await;
    // The start of what it wrote is dropped, in the middle of one of them.
    assert!(!said.contains("token"), "{said}");
    assert!(said.contains(&format!("[{TOKEN_NAME}]")), "{said}");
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
    // What a Halter that was killed left there. Go leaves each folder it downloads so that nothing
    // in it can be removed.
    let temp = place.path("home/.halter/temp/s1.mcp-example");
    fs::create_dir_all(temp.join("a/b")).unwrap();
    fs::write(temp.join("a/b/left"), "").unwrap();
    let closed = Permissions::from_mode(0o555);
    fs::set_permissions(temp.join("a/b"), closed.clone()).unwrap();
    fs::set_permissions(temp.join("a"), closed).unwrap();
    let left = "cd $TMPDIR && mkdir -p a/b && echo left > a/b/c && chmod 555 a/b a";
    for _ in 0..2 {
        let mut server = Server::start(&sandbox);
        assert_eq!(server.does("ls -A $TMPDIR").await, "0");
        assert_eq!(server.does(left).await, "0");
        server.end().await;
        assert!(!temp.exists());
    }
}

/// Set for a test that plays a Halter with a running server, until it is killed.
const PLAYS_HALTER: &str = "HALTER_TEST_PLAYS_HALTER";

/// What comes before the pipe's path in the output of that test.
const PIPE_AT: &str = "the server holds ";

/// Starts a server that holds a named pipe open, says where the pipe is, and waits.
#[expect(
    clippy::print_stdout,
    reason = "the test that started this one reads it"
)]
async fn play_halter() {
    let place = Place::new();
    let mut settings = place.settings();
    settings.workspace = ServerWorkspace::Write;
    let made = Command::new("mkfifo").arg(place.path("work/held")).status();
    assert!(made.is_ok_and(|status| status.success()));
    println!("\n{PIPE_AT}{}", place.path("work/held").display());
    let mut server = place.start_in_workspace(&settings).await;
    // The first process of a session of its own holds the pipe as well as the server.
    let apart = in_its_own_session("sleep 60");
    let held = server
        .does(&format!("exec 3> held; {apart} & echo ready >&3"))
        .await;
    assert_eq!(held, "0");
    std::future::pending::<()>().await;
}

#[tokio::test]
async fn a_server_is_gone_once_halter_is_killed() {
    if std::env::var_os(PLAYS_HALTER).is_some() {
        play_halter().await;
    }
    let test = "server::a_server_is_gone_once_halter_is_killed";
    let mut halter = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(PLAYS_HALTER, "yes")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let said = std::io::BufReader::new(halter.stdout.take().unwrap());
    let (ready, is_ready) = tokio::sync::oneshot::channel();
    let (gone, is_gone) = tokio::sync::oneshot::channel();
    // A thread of its own, since a test that failed would wait for one of the runtime's.
    std::thread::spawn(move || {
        let pipe = said
            .lines()
            .find_map(|line| Some(line.unwrap().strip_prefix(PIPE_AT)?.to_owned()));
        let pipe = PathBuf::from(pipe.expect("the other test says where the pipe is"));
        let mut held = fs::File::open(&pipe).unwrap();
        let mut said = [0; 6];
        held.read_exact(&mut said).unwrap();
        ready.send(()).unwrap();
        held.read_to_end(&mut Vec::new()).unwrap();
        gone.send(pipe).unwrap();
    });
    within_3_seconds(is_ready).await.unwrap();
    halter.kill().unwrap();
    halter.wait().unwrap();
    let pipe = within_3_seconds(is_gone).await.unwrap();
    // The one that was killed left its folder.
    let scratch = pipe.ancestors().nth(2).unwrap();
    fs::remove_dir_all(scratch).unwrap();
}
