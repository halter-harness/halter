//! The process that runs a model: what its sandbox stops and what it leaves open, seen from
//! inside, with a small perl script in place of the program.

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;

use halter_core::model_process::{ModelProcess, ModelRun, ModelStartError};
use halter_core::sandbox::session_sandbox::SandboxProgram;

#[cfg(target_os = "linux")]
use crate::support::write_program;
use crate::support::{Scratch, clock, within_3_seconds};

/// The system's perl by its own name, since `/usr/bin/perl` starts another program on macOS and
/// one in this sandbox may not.
fn perl() -> PathBuf {
    if cfg!(target_os = "linux") {
        return PathBuf::from("/usr/bin/perl");
    }
    let programs = fs::read_dir("/usr/bin").expect("the system has programs");
    programs
        .filter_map(|entry| Some(entry.ok()?.path()))
        .find(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("perl5.") && name.ends_with(|last: char| last.is_ascii_digit())
        })
        .expect("macOS has a perl")
}

#[cfg(target_os = "linux")]
fn sandbox() -> SandboxProgram {
    SandboxProgram::Bubblewrap {
        program: PathBuf::from("bwrap"),
        version: String::new(),
        entry: PathBuf::from(env!("CARGO_BIN_EXE_halter")),
    }
}

#[cfg(target_os = "macos")]
fn sandbox() -> SandboxProgram {
    SandboxProgram::Seatbelt {
        entry: PathBuf::from(env!("CARGO_BIN_EXE_halter")),
    }
}

/// A run of the perl `script` with the model file `outside/model.gguf`, which holds `weights`.
fn run_of(scratch: &Scratch, script: &str, more: &[&Path]) -> ModelRun {
    run_in(&scratch.path("temp"), scratch, script, more)
}

/// Does what [`run_of`] does, with `folder` as the one to write to.
fn run_in(folder: &Path, scratch: &Scratch, script: &str, more: &[&Path]) -> ModelRun {
    let model = scratch.path("outside/model.gguf");
    fs::write(&model, "weights").expect("the scratch folder is writable");
    let run = ModelRun::new(&perl(), &[model], folder).expect("each path is there");
    let model = run.first_file().expect("the run has a file");
    let paths = [model.into(), run.socket().into()];
    let arguments = ["-e".into(), script.into()].into_iter().chain(paths);
    let more = more.iter().map(|&path| OsString::from(path));
    let arguments: Vec<OsString> = arguments.chain(more).collect();
    run.with_arguments(arguments)
}

async fn start(scratch: &Scratch, run: &ModelRun) -> Result<ModelProcess, ModelStartError> {
    let outside = scratch.path("home/.ssh/id_test");
    within_3_seconds(ModelProcess::start(&sandbox(), run, &outside, &clock())).await
}

/// What the program sends to the first who connects to its socket. It has to be there already.
async fn answer(process: &mut ModelProcess, socket: &Path) -> String {
    let connected = async {
        loop {
            if let Ok(stream) = UnixStream::connect(socket) {
                return stream;
            }
            tokio::task::yield_now().await;
        }
    };
    let clock = clock();
    let mut stream = tokio::select! {
        stream = within_3_seconds(connected) => stream,
        words = process.ended(&clock) => panic!("the program ended: {words}"),
    };
    let mut answer = String::new();
    let read = stream.read_to_string(&mut answer);
    read.expect("the program answers");
    answer
}

/// Whether a program that was started with this path still runs. One that has ended and only waits
/// to be counted has no arguments left.
fn runs_with(path: &Path) -> bool {
    let listed = Command::new("ps")
        .args(["-A", "-ww", "-o", "args="])
        .output();
    let listed = listed.expect("ps starts").stdout;
    let path = path.to_str().expect("the path is text");
    String::from_utf8_lossy(&listed)
        .lines()
        .any(|line| line.contains(path) && line.contains("perl"))
}

/// Makes the socket, answers the first who connects with `$said`, and waits for the end.
const SERVE: &str = r#"
use Socket;
socket(my $server, PF_UNIX, SOCK_STREAM, 0) or die "socket: $!";
bind($server, sockaddr_un($ARGV[1])) or die "bind: $!";
listen($server, 1);
accept(my $client, $server);
syswrite($client, $said);
close($client);
sleep 60;
"#;

#[tokio::test]
async fn a_model_program_reaches_its_model_its_folder_and_its_socket_and_nothing_else() {
    let scratch = Scratch::new();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let key = scratch.path("home/.ssh/id_test");
    let tries = format!(
        r#"my $said = "";
        sub tried {{ $said .= "$_[0] " if $_[1]; }}
        my ($model, $socket, $key, $work) = @ARGV;
        my ($weights_file, $change_file, $new_file, $secret_file, $beside_file, $code_file, $made_file, $users_file, $null_file);
        tried("model", open($weights_file, "<", $model) && <$weights_file> eq "weights");
        tried("change-model", open($change_file, ">>", $model));
        tried("folder", open($new_file, ">", "$ENV{{TMPDIR}}/new") && print $new_file "new");
        tried("null", open($null_file, ">", "/dev/null") && print $null_file "new");
        tried("key", open($secret_file, "<", $key));
        tried("beside-model", opendir($beside_file, $model =~ s|/[^/]*$||r) && grep {{ /other/ }} readdir $beside_file);
        tried("project", opendir($code_file, $work) && grep {{ /code/ }} readdir $code_file);
        tried("change-project", open($made_file, ">", "$work/new"));
        tried("passwords", open($users_file, "<", "/etc/passwd"));
        use Socket;
        socket(my $i, PF_INET, SOCK_STREAM, 0);
        tried("port", connect($i, sockaddr_in({port}, INADDR_LOOPBACK)));
        socket(my $j, PF_INET, SOCK_STREAM, 0);
        tried("listen", bind($j, sockaddr_in(0, INADDR_ANY)) && listen($j, 1)
            && "{system}" eq "macos");
        socket(my $k, PF_UNIX, SOCK_STREAM, 0);
        tried("other-socket", connect($k, sockaddr_un("$work/s")));
        if ("{system}" eq "macos") {{
            my $child = fork();
            exit if defined $child && $child == 0;
            tried("fork", defined $child);
            for my $about ([38], [49], [14, 1]) {{
                my $words = "\0" x 1048576;
                my $size = pack("Q", 1048576);
                my @asked = (1, @$about, {own});
                my $failed = syscall(202, pack("i*", @asked), scalar(@asked), $words, $size, 0, 0);
                tried("process", !$failed && index($words, "sandbox") >= 0);
            }}
            # sysctlbyname
            my $name = "net.inet.tcp.pcblist_n";
            my ($list, $size) = ("\0" x 1048576, pack("Q", 1048576));
            tried("connections", !syscall(274, $name, length($name), $list, $size, 0, 0));
        }}
        $said .= join ",", sort grep {{ !/^(PWD|__CF_USER_TEXT_ENCODING)$/ }} keys %ENV;
        {SERVE}"#,
        system = std::env::consts::OS,
        own = std::process::id(),
    );
    let work = scratch.path("work");
    fs::write(work.join("code"), "").unwrap();
    fs::write(scratch.path("outside/other"), "").unwrap();
    let _others = std::os::unix::net::UnixListener::bind(work.join("s"));
    let run = run_of(&scratch, &tries, &[&key, &work]);
    let mut process = start(&scratch, &run).await.unwrap();
    let said = answer(&mut process, &run.socket()).await;
    assert_eq!(said, "model folder null HOME,TMPDIR");

    assert!(runs_with(&run.socket()));
    process.stop(&clock()).await;
    assert!(!runs_with(&run.socket()));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_model_program_does_not_learn_which_machine_this_is() {
    let scratch = Scratch::new();
    let program = Path::new("/usr/sbin/ioreg");
    let asks = ["-r", "-d", "1", "-c", "IOPlatformExpertDevice"];
    let plain = Command::new(program).args(asks).output().unwrap().stdout;
    let plain = String::from_utf8_lossy(&plain).into_owned();
    let run = ModelRun::new(program, &[], &scratch.path("temp")).unwrap();
    let run = run.with_arguments(asks.map(OsString::from));
    let mut process = start(&scratch, &run).await.unwrap();
    let words = within_3_seconds(process.ended(&clock())).await;
    // A failure shows neither text, since they may hold what names this machine.
    let is_told = words.contains("\"manufacturer\"");
    assert!(is_told, "the program learns nothing of the machine");
    for name in ["IOPlatformSerialNumber", "IOPlatformUUID"] {
        assert!(plain.contains(name), "{name} is not there outside");
        assert!(!words.contains(name), "{name} is told inside");
    }
}

#[tokio::test]
async fn a_program_is_reached_however_long_the_path_of_its_folder_is() {
    let scratch = Scratch::new();
    let deep = scratch.path("temp").join("d".repeat(120));
    fs::create_dir(&deep).unwrap();
    // The sandbox maps root to another user, who must still be able to write there.
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o777)).unwrap();
    let run = run_in(&deep, &scratch, &format!("my $said = 'up'; {SERVE}"), &[]);
    let mut process = start(&scratch, &run).await.unwrap();
    let way = run.way_to_the_socket().unwrap();
    assert_eq!(answer(&mut process, way.path()).await, "up");
}

#[tokio::test]
async fn a_program_that_is_dropped_ends() {
    let scratch = Scratch::new();
    let run = run_of(&scratch, &format!("my $said = 'up'; {SERVE}"), &[]);
    let mut process = start(&scratch, &run).await.unwrap();
    assert_eq!(answer(&mut process, &run.socket()).await, "up");
    drop(process);
    let ended = async {
        while UnixStream::connect(run.socket()).is_ok() {
            tokio::task::yield_now().await;
        }
    };
    within_3_seconds(ended).await;
}

#[tokio::test]
async fn a_program_that_ends_by_itself_leaves_its_last_words() {
    let scratch = Scratch::new();
    let script = "$| = 1; print 'no '; print STDERR 'x' x 9000, ' tensor'; exit 1";
    let mut process = start(&scratch, &run_of(&scratch, script, &[]))
        .await
        .unwrap();
    let words = within_3_seconds(process.ended(&clock())).await;
    assert!(words.ends_with("xx tensor"), "{words}");
    assert_eq!(words.len(), 4096);
    // It says the same when it is asked again.
    assert_eq!(within_3_seconds(process.ended(&clock())).await, words);

    let printed = run_of(&scratch, "print 'on standard output'", &[]);
    let mut process = start(&scratch, &printed).await.unwrap();
    let words = within_3_seconds(process.ended(&clock())).await;
    assert_eq!(words, "on standard output");
}

#[tokio::test]
async fn a_program_that_ended_can_still_be_stopped() {
    let scratch = Scratch::new();
    let run = run_of(&scratch, "print 'done'", &[]);
    let mut process = start(&scratch, &run).await.unwrap();
    assert_eq!(within_3_seconds(process.ended(&clock())).await, "done");
    within_3_seconds(process.stop(&clock())).await;
}

#[tokio::test]
async fn a_start_fails_when_the_program_cannot_be_started() {
    let scratch = Scratch::new();
    let program = scratch.path("outside/model-server");
    fs::write(&program, "no program").unwrap();
    let run = ModelRun::new(&program, &[], &scratch.path("temp")).unwrap();
    let failed = start(&scratch, &run).await.err();
    let refused = "Permission denied (os error 13)".to_owned();
    assert_eq!(failed, Some(ModelStartError::NotStarted(refused)));
}

/// The first part leads to its file by one link. The second goes on through another link and a
/// folder that is one, as in Hugging Face's own cache.
#[tokio::test]
async fn the_parts_of_a_model_keep_their_names_when_they_are_links() {
    let scratch = Scratch::new();
    let files = ["m-00001-of-00002.gguf", "m-00002-of-00002.gguf"]
        .map(|part| scratch.path("outside").join(part));
    let blobs = scratch.path("home/blobs");
    fs::create_dir(&blobs).unwrap();
    fs::write(blobs.join("one"), "first").unwrap();
    fs::write(blobs.join("two"), "second").unwrap();
    symlink(&blobs, scratch.path("home/linked")).unwrap();
    symlink("./../linked/two", scratch.path("home/.ssh/snapshot")).unwrap();
    symlink(blobs.join("one"), &files[0]).unwrap();
    symlink("../home/.ssh/snapshot", &files[1]).unwrap();

    let run = ModelRun::new(&perl(), &files, &scratch.path("temp")).unwrap();
    let first = run.first_file().unwrap().to_owned();
    assert_eq!(first.file_name(), files[0].file_name());
    let script = "my $second = $ARGV[0] =~ s/00001-/00002-/r;
        for ($ARGV[0], $second) { open(my $part, '<', $_) or die $!; print <$part>, ' ' }";
    let run = run.with_arguments(["-e".into(), script.into(), first.into()]);
    let mut process = start(&scratch, &run).await.unwrap();
    let words = within_3_seconds(process.ended(&clock())).await;
    assert_eq!(words, "first second");
}

#[test]
fn a_run_refuses_paths_that_cannot_work_and_a_folder_with_the_program_or_the_model_in_it() {
    let scratch = Scratch::new();
    let folder = scratch.path("temp");
    let refused = |program: &Path, files: &[PathBuf], folder: &Path| {
        ModelRun::new(program, files, folder)
            .unwrap_err()
            .to_string()
    };
    let missing = [scratch.path("outside/missing.gguf")];
    assert!(refused(&perl(), &missing, &folder).starts_with("No such file"));

    let circle = [scratch.path("outside/circle.gguf")];
    symlink(&circle[0], &circle[0]).unwrap();
    assert_eq!(
        refused(&perl(), &circle, &folder),
        "too many links lead to it"
    );

    let inside = folder.join("program");
    fs::write(&inside, "").unwrap();
    let outside = scratch.path("outside/link.gguf");
    symlink(&inside, &outside).unwrap();
    for said in [
        refused(&inside, &[], &folder),
        refused(&perl(), std::slice::from_ref(&inside), &folder),
        refused(&perl(), &[outside], &folder),
    ] {
        assert!(
            said.starts_with("the program could change what lies in"),
            "{said}"
        );
    }
}

#[test]
fn the_program_is_not_started_where_the_sandbox_lets_something_through() {
    let scratch = Scratch::new();
    let key = scratch.path("home/.ssh/id_test");
    let missing = scratch.path("home/missing");
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let open = listener.local_addr().unwrap().port();
    let both = "could connect to a port and read a file outside\n";
    // Port 0 is one that nothing can listen on.
    for (port, file, output, errors) in [
        (open, &key, both, ""),
        (open, &missing, "could connect to a port\n", ""),
        (0, &key, "could read a file outside\n", ""),
        (0, &missing, "holds\n", "it runs\n"),
    ] {
        // The status goes to standard output, and the program is given a file that is open.
        let ran = Command::new("sh")
            .args(["-c", r#"exec "$0" "$@" 3>&1 4</dev/null"#])
            .arg(env!("CARGO_BIN_EXE_halter"))
            .args(["model-entry", "--port", &port.to_string(), "--file"])
            .arg(file)
            .args(["--status-fd", "3", "--", "/bin/sh", "-c"])
            .arg("(: <&4) 2>/dev/null && echo it has the file || echo it runs")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(ran.stdout).unwrap(), output);
        assert_eq!(String::from_utf8(ran.stderr).unwrap(), errors);
        assert_eq!(ran.status.success(), !errors.is_empty());
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_start_fails_where_the_sandbox_does_not_hold_or_says_nothing() {
    let scratch = Scratch::new();
    let run = run_of(&scratch, "print 'it runs'", &[]);
    let outside = scratch.path("home/.ssh/id_test");
    let start = |script: &str| {
        let program = scratch.path("outside/bwrap");
        write_program(&program, script);
        let sandbox = SandboxProgram::Bubblewrap {
            program,
            version: String::new(),
            entry: PathBuf::from(env!("CARGO_BIN_EXE_halter")),
        };
        let (run, outside) = (&run, &outside);
        async move {
            ModelProcess::start(&sandbox, run, outside, &clock())
                .await
                .err()
        }
    };
    // Starts what it is given with no sandbox around it.
    let open = format!(
        "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift 2\nexec '{}' \"$@\"\n",
        env!("CARGO_BIN_EXE_halter")
    );
    let could = "connect to a port and read a file outside".to_owned();
    let failed = within_3_seconds(start(&open)).await;
    assert_eq!(failed, Some(ModelStartError::DoesNotHold(could)));
    let failed = within_3_seconds(start("#!/bin/sh\necho no namespaces >&2\nexit 1\n")).await;
    let said = "no namespaces".to_owned();
    assert_eq!(failed, Some(ModelStartError::NotStarted(said)));
}

#[tokio::test]
async fn a_start_needs_a_file_that_halter_itself_can_read() {
    let scratch = Scratch::new();
    let run = run_of(&scratch, "print 'it runs'", &[]);
    let missing = scratch.path("home/missing");
    let (sandbox, clock) = (sandbox(), clock());
    let started = ModelProcess::start(&sandbox, &run, &missing, &clock);
    let failed = within_3_seconds(started).await.err();
    assert!(matches!(failed, Some(ModelStartError::NotReady(_))));
}
