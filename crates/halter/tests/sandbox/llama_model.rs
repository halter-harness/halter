//! A model that Halter runs: started at the first call, asked over its socket, started again once
//! after a crash, and one at a time. A small perl script in the real sandbox stands in for
//! llama.cpp, and a file beside it says what it does.
//!
//! The script needs perl in its sandbox, which only Linux's lets a test add.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::file_lock::FileLock;
use halter_core::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelProgress, ModelRequest,
};
use halter_core::model_list::{LocalFile, LocalModel, ModelList, ModelSpeed, ModelTest, ToolCalls};
use halter_core::sandbox::session_sandbox::SandboxProgram;
use halter_core::server_url::ServerUrl;
use halter_core::sha256::sha256_hex;
use halter_models::{
    LlamaModel, LlamaSetup, NotTested, ProgramArchive, ProgramSource, while_no_model_runs,
};

use crate::support::{Scratch, clock, within_3_seconds, write_program};

/// A server for one connection at a time. It says its arguments and its template in the reply.
const SERVER: &str = r#"#!/usr/bin/perl
use strict; use Socket;
my %given = @ARGV[0..7];
open(my $model, "<", $given{"-m"}) or die "no model";
my ($here) = $0 =~ m{(.*)/};
open(my $file, "<", "$here/does") or die "nothing to do";
my $does = <$file>;
die "the file is broken\n" if $does eq "broken";
my $template = "none";
if (my ($at) = grep { $ARGV[$_] eq "--chat-template-file" } 0..$#ARGV) {
    open(my $text, "<", $ARGV[$at + 1]) or die "no template";
    $template = <$text>;
}
$SIG{PIPE} = "IGNORE";
socket(my $server, PF_UNIX, SOCK_STREAM, 0) or die;
bind($server, sockaddr_un($given{"--host"})) or die;
listen($server, 9);
my $asked = 0;
while (accept(my $client, $server)) {
    my ($head, $body) = ("", "");
    while ($head !~ /\r\n\r\n/) { sysread($client, $head, 65536, length $head) or last }
    ($head, $body) = split(/\r\n\r\n/, $head, 2);
    my ($length) = ($head =~ /content-length: (\d+)/i, 0);
    while (length $body < $length) { sysread($client, $body, 65536, length $body) or last }
    my ($status, $type, $answer) = ("200 OK", "text/event-stream", "");
    if ($head =~ m{^GET /health }) {
        # Not at the first time, as while a model loads.
        $status = "503 Loading" if $asked++ == 0 || $does eq "slow";
    } else {
        die "it has not loaded\n" if $asked < 2;
        die "it is out of memory\n" if $does eq "crash";
        if ($body !~ /"stream":true/) {
            # The test of the model. A second try can go better than the first.
            my ($run) = $given{"--host"} =~ m{(.*)/};
            open(my $tests, ">>", "$run/tests") or die "no folder"; syswrite($tests, "test\n"); close($tests);
            my $tries = -s "$run/tests";
            my $path = $does eq "no tools" || ($does eq "second try" && $tries < 9) ? "" : "notes/july.txt";
            $status = "400 Bad Request" if $does eq "no template";
            $status = "500 Error" if $does eq "no memory";
            $answer = qq({"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[)
                . qq({"function":{"name":"read_file","arguments":"{\\"path\\":\\"$path\\"}"}}]}}],)
                . qq("timings":{"prompt_per_second":290.4,"predicted_per_second":37.6}});
            syswrite($client, "HTTP/1.1 $status\r\nconnection: close\r\ncontent-length: "
                . length($answer) . "\r\n\r\n$answer");
            close($client);
            next;
        }
        my $said = "$given{'--alias'} $given{'-c'} $template";
        $answer = qq(data: {"choices":[],"prompt_progress":{"total":9,"cache":1,"processed":7}}\n\n)
            if $body =~ /"return_progress":true/;
        $answer .= qq(data: {"model":"made-up","choices":[{"index":0,"delta":{"content":"$said"}}]}\n\n)
            . qq(data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n);
        $answer .= "data: [DONE]\n\n" unless $does eq "cut";
    }
    $length = length $answer;
    $length += 9 if $does eq "cut";
    syswrite($client, "HTTP/1.1 $status\r\ncontent-type: $type\r\nconnection: close\r\n"
        . "content-length: $length\r\n\r\n$answer");
    close($client);
}
"#;

/// What the model file holds.
const MODEL: &[u8] = b"made-up weights";

/// bubblewrap with the system's programs added to what a sandbox shows.
fn sandbox_with_perl(scratch: &Scratch) -> SandboxProgram {
    let program = scratch.path("outside/bwrap-with-perl");
    write_program(
        &program,
        "#!/bin/sh\nexec bwrap --ro-bind /usr/bin /usr/bin \"$@\"\n",
    );
    SandboxProgram::Bubblewrap {
        program,
        version: String::new(),
        entry: PathBuf::from(env!("CARGO_BIN_EXE_halter")),
    }
}

/// Halter's home folder.
fn home(scratch: &Scratch) -> PathBuf {
    scratch.path("home/.halter")
}

/// The setup for a program that `does` this.
fn set_up(scratch: &Scratch, does: &str) -> LlamaSetup {
    let program = ProgramSource::program_in(&home(scratch).join("llama.cpp"));
    let its_folder = program.parent().expect("it is in a folder");
    fs::create_dir_all(its_folder).expect("the scratch folder is writable");
    write_program(&program, SERVER);
    let model = scratch.path("outside/model.gguf");
    fs::write(&model, MODEL).expect("the scratch folder is writable");
    fs::write(home(scratch).join("models.toml"), "version = 1\n").expect("so is the home folder");
    let file = LocalFile::at(model, sha256_hex(MODEL)).expect("it was just written");
    // It is there, so nobody is asked for it.
    let nowhere = ServerUrl::parse("http://127.0.0.1:9").expect("it is an address");
    let archive = ProgramArchive {
        name: "made-up.tar.gz".to_owned(),
        bytes: 1,
        sha256: String::new(),
    };
    let setup = LlamaSetup {
        model: LocalModel {
            id: "example-8b".to_owned(),
            files: vec![file],
            window_tokens: 65_536,
            template: None,
            test: Some(ModelTest {
                tool_calls: ToolCalls::Work,
                speed: None,
            }),
        },
        program: ProgramSource::at(&nowhere, archive).expect("it is a site"),
        window_tokens: 65_536,
        home: home(scratch),
        sandbox: sandbox_with_perl(scratch),
        session: "made-up-session".to_owned(),
    };
    now_does(scratch, does);
    setup
}

fn now_does(scratch: &Scratch, does: &str) {
    let program = ProgramSource::program_in(&home(scratch).join("llama.cpp"));
    fs::write(program.with_file_name("does"), does).expect("the scratch folder is writable");
}

fn request() -> ModelRequest {
    ModelRequest {
        system: "Be brief.".to_owned(),
        tools: Vec::new(),
        messages: vec![Message::User {
            text: "hello".to_owned(),
            pictures: Vec::new(),
        }],
        max_output_tokens: 100,
        effort: None,
    }
}

/// Where the program listens.
fn socket(scratch: &Scratch) -> PathBuf {
    home(scratch).join("llama.cpp/run/model.sock")
}

/// Ends when the program of this test's model listens. It has read what it does by then.
async fn listens(scratch: &Scratch) {
    while !socket(scratch).exists() {
        tokio::task::yield_now().await;
    }
}

/// Asks the model once and returns the reply's text. While the program loads, the
/// clock runs on.
async fn ask(
    model: &LlamaModel<ManualClock>,
    clock: &ManualClock,
    scratch: &Scratch,
) -> Result<String, ModelFailure> {
    let (deltas, _text) = DeltaSink::channel();
    ask_with(&deltas, model, clock, scratch).await
}

/// Does what [`ask`] does, with a tool that the model may call.
async fn ask_for_tools(
    model: &LlamaModel<ManualClock>,
    clock: &ManualClock,
    scratch: &Scratch,
) -> Result<String, ModelFailure> {
    let (deltas, _text) = DeltaSink::channel();
    let mut request = request();
    request.tools.push(halter_core::tool::ToolSpec {
        name: "look".to_owned(),
        description: "Looks.".to_owned(),
        input_schema: serde_json::json!({"type": "object"}),
    });
    ask_this(&request, &deltas, model, clock, scratch).await
}

/// Does what [`ask`] does, with the live part of the reply in `deltas`.
async fn ask_with(
    deltas: &DeltaSink,
    model: &LlamaModel<ManualClock>,
    clock: &ManualClock,
    scratch: &Scratch,
) -> Result<String, ModelFailure> {
    ask_this(&request(), deltas, model, clock, scratch).await
}

async fn ask_this(
    request: &ModelRequest,
    deltas: &DeltaSink,
    model: &LlamaModel<ManualClock>,
    clock: &ManualClock,
    scratch: &Scratch,
) -> Result<String, ModelFailure> {
    let time_goes_on = async {
        loop {
            listens(scratch).await;
            clock
                .advance_through_sleep(Duration::from_millis(200))
                .await;
        }
    };
    let asked = async {
        tokio::select! {
            reply = model.call(request, deltas) => reply,
            () = time_goes_on => unreachable!(),
        }
    };
    let reply = within_3_seconds(asked).await?;
    let text = |block: &Block| match block {
        Block::Text { text } => Some(text.clone()),
        _ => None,
    };
    Ok(reply.blocks.iter().filter_map(text).collect())
}

fn stopped(message: &str) -> Result<String, ModelFailure> {
    Err(ModelFailure::LocalModelStopped {
        message: message.to_owned(),
    })
}

#[tokio::test]
async fn the_first_call_starts_the_model_and_the_next_ones_use_it() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let mut setup = set_up(&scratch, "serve");
    setup.model.template = Some("a template".to_owned());
    // What a killed session left behind.
    fs::create_dir(home(&scratch).join("llama.cpp/run")).unwrap();
    fs::write(socket(&scratch), "").unwrap();
    let model = LlamaModel::new(setup, clock.clone());
    let reply = ask(&model, &clock, &scratch).await;
    assert_eq!(reply.unwrap(), "example-8b 65536 a template");
    // A new start would read this and end.
    now_does(&scratch, "broken");
    let reply = ask(&model, &clock, &scratch).await;
    assert_eq!(reply.unwrap(), "example-8b 65536 a template");
}

#[tokio::test]
async fn a_call_says_how_much_of_the_conversation_the_model_has_read() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let model = LlamaModel::new(set_up(&scratch, "serve"), clock.clone());
    let (deltas, _text) = DeltaSink::channel();
    ask_with(&deltas, &model, &clock, &scratch).await.unwrap();
    let read = ModelProgress::Reading { read: 7, tokens: 9 };
    assert_eq!(*deltas.progress().borrow(), Some(read));
    // It is loaded, so a call that ends before the model has read a word says nothing.
    now_does(&scratch, "broken");
    let (deltas, _text) = DeltaSink::channel();
    let request = request();
    tokio::select! {
        biased;
        _ = model.call(&request, &deltas) => panic!("it has not read anything yet"),
        () = std::future::ready(()) => {}
    }
    assert_eq!(*deltas.progress().borrow(), None);
}

#[tokio::test]
async fn a_model_that_crashes_is_started_again_once() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let model = LlamaModel::new(set_up(&scratch, "crash"), clock.clone());
    let twice = stopped("it ended twice, the last time with: it is out of memory");
    for _ in 0..2 {
        assert_eq!(
            ask(&model, &clock, &scratch).await,
            Err(ModelFailure::ConnectionLost)
        );
        assert_eq!(ask(&model, &clock, &scratch).await, twice);
    }
    assert_eq!(
        ask(&model, &clock, &scratch).await,
        Err(ModelFailure::ConnectionLost)
    );
    now_does(&scratch, "serve");
    let whole = Ok("example-8b 65536 none".to_owned());
    assert_eq!(ask(&model, &clock, &scratch).await, whole);
}

#[tokio::test]
async fn a_whole_reply_makes_the_next_crash_the_first_again() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let model = LlamaModel::new(set_up(&scratch, "broken"), clock.clone());
    assert_eq!(
        ask(&model, &clock, &scratch).await,
        Err(ModelFailure::ConnectionLost)
    );
    now_does(&scratch, "serve");
    ask(&model, &clock, &scratch).await.unwrap();
    end_the_program(&scratch);
    now_does(&scratch, "broken");
    assert_eq!(
        ask(&model, &clock, &scratch).await,
        Err(ModelFailure::ConnectionLost)
    );
    let twice = stopped("it ended twice, the last time with: the file is broken");
    assert_eq!(ask(&model, &clock, &scratch).await, twice);
}

/// Kills the program of this test's model.
fn end_the_program(scratch: &Scratch) {
    let socket = socket(scratch);
    let ended = std::process::Command::new("pkill")
        .args(["-9", "-f"])
        .arg(format!("^/usr/bin/perl .*{}", socket.display()))
        .status();
    assert!(ended.expect("pkill starts").success());
}

#[tokio::test]
async fn a_model_also_runs_under_a_home_folder_with_a_long_path() {
    let scratch = Scratch::for_a_socket();
    let mut setup = set_up(&scratch, "serve");
    let deep = scratch.path("home").join("d".repeat(120));
    fs::rename(home(&scratch), &deep).unwrap();
    symlink(&deep, home(&scratch)).unwrap();
    setup.home = deep;
    let clock = clock();
    let model = LlamaModel::new(setup, clock.clone());
    let reply = ask(&model, &clock, &scratch).await;
    assert_eq!(reply.unwrap(), "example-8b 65536 none");
}

#[tokio::test]
async fn a_reply_that_is_cut_off_does_not_end_the_model() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let model = LlamaModel::new(set_up(&scratch, "cut"), clock.clone());
    for _ in 0..3 {
        let given_time_to_end = clock.advance_through_sleep(Duration::from_secs(1));
        let both = async { tokio::join!(ask(&model, &clock, &scratch), given_time_to_end) };
        let (reply, ()) = within_3_seconds(both).await;
        assert_eq!(reply, Err(ModelFailure::ConnectionLost));
    }
}

#[tokio::test]
async fn one_session_at_a_time_runs_a_model() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let setup = set_up(&scratch, "serve");
    let model = LlamaModel::new(setup.clone(), clock.clone());
    ask(&model, &clock, &scratch).await.unwrap();
    let mut others = setup;
    others.session = "another-session".to_owned();
    let other = LlamaModel::new(others, clock.clone());
    let told = stopped("session made-up-session runs a model, and one runs at a time");
    assert_eq!(ask(&other, &clock, &scratch).await, told);
    drop(model);
    ask(&other, &clock, &scratch).await.unwrap();
}

#[tokio::test]
async fn a_start_goes_on_when_its_call_is_dropped() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let setup = set_up(&scratch, "serve");
    // Without the program its start waits for this lock, as while another session downloads it.
    let programs = home(&scratch).join("llama.cpp");
    let program = ProgramSource::program_in(&programs);
    let elsewhere = scratch.path("outside/llama-server");
    fs::rename(&program, &elsewhere).unwrap();
    let download = FileLock::try_take(&programs.join("lock")).unwrap().unwrap();
    let model = LlamaModel::new(setup.clone(), clock.clone());
    let (deltas, _text) = DeltaSink::channel();
    let request = request();
    let begins = async {
        tokio::select! {
            _ = model.call(&request, &deltas) => panic!("there is no program yet"),
            () = clock.advance_through_sleep(Duration::from_secs(1)) => {}
        }
    };
    within_3_seconds(begins).await;

    let other = LlamaModel::new(setup, clock.clone());
    let told = stopped("session made-up-session runs a model, and one runs at a time");
    assert_eq!(ask(&other, &clock, &scratch).await, told);
    fs::rename(&elsewhere, &program).unwrap();
    drop(download);
    let looks_again = clock.advance_through_sleep(Duration::from_secs(1));
    let both = async { tokio::join!(ask(&model, &clock, &scratch), looks_again) };
    let (reply, ()) = within_3_seconds(both).await;
    assert_eq!(reply.unwrap(), "example-8b 65536 none");
}

#[tokio::test]
async fn a_model_that_does_not_load_is_given_up() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let model = LlamaModel::new(set_up(&scratch, "slow"), clock.clone());
    let too_long = stopped("it did not load within 10 minutes");
    let (deltas, _text) = DeltaSink::channel();
    let request = request();
    let wait = async {
        clock.advance_through_sleep(Duration::from_mins(10)).await;
        std::future::pending::<()>().await;
    };
    let asked = async {
        tokio::select! {
            reply = model.call(&request, &deltas) => reply.map(|_| String::new()),
            () = wait => unreachable!(),
        }
    };
    assert_eq!(within_3_seconds(asked).await, too_long);
    assert_eq!(*deltas.progress().borrow(), Some(ModelProgress::Loading));
}

#[tokio::test]
async fn a_call_that_is_dropped_while_the_model_loads_leaves_it_to_the_next() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let model = LlamaModel::new(set_up(&scratch, "serve"), clock.clone());
    let (deltas, _text) = DeltaSink::channel();
    let request = request();
    let looked_once = async {
        listens(&scratch).await;
        clock
            .advance_through_sleep(Duration::from_millis(200))
            .await;
    };
    let loads = async {
        tokio::select! {
            _ = model.call(&request, &deltas) => panic!("it answers before it has loaded"),
            () = looked_once => {}
        }
    };
    within_3_seconds(loads).await;
    now_does(&scratch, "broken");
    ask(&model, &clock, &scratch).await.unwrap();
}

#[tokio::test]
async fn a_file_that_changed_is_not_used() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let setup = set_up(&scratch, "serve");
    let file = setup.model.files[0].path.clone();
    let told = stopped(&format!(
        "{} has changed since Halter checked it",
        file.display()
    ));
    // As long as before, and shorter.
    for other in [&b"other   weights"[..], b"other"] {
        write_later(&file, other);
        let model = LlamaModel::new(setup.clone(), clock.clone());
        assert_eq!(ask(&model, &clock, &scratch).await, told);
    }
    fs::remove_file(&file).unwrap();
    let model = LlamaModel::new(setup, clock.clone());
    let gone = ask(&model, &clock, &scratch).await.unwrap_err().to_string();
    assert!(gone.contains("cannot read"), "{gone}");
}

#[tokio::test]
async fn a_file_with_only_another_date_is_used_and_its_date_is_noted() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let setup = set_up(&scratch, "serve");
    let known = setup.model.clone();
    ModelList::add_local_model(&home(&scratch), known.clone(), &clock)
        .await
        .unwrap();
    write_later(&known.files[0].path, MODEL);
    let model = LlamaModel::new(setup, clock.clone());
    ask(&model, &clock, &scratch).await.unwrap();
    let list = ModelList::read(&home(&scratch)).unwrap();
    let noted = list.local_model(&sha256_hex(MODEL)).unwrap();
    assert_eq!(noted.files[0].bytes, known.files[0].bytes);
    assert!(noted.files[0].changed > known.files[0].changed);
}

/// Writes `bytes` to `file` as if an hour later.
fn write_later(file: &Path, bytes: &[u8]) {
    let before = fs::metadata(file).and_then(|it| it.modified());
    fs::write(file, bytes).expect("the scratch folder is writable");
    let later = before.expect("it has a date") + Duration::from_hours(1);
    let file = fs::File::options().write(true).open(file);
    let dated = file.and_then(|file| file.set_modified(later));
    dated.expect("its date can be set");
}

/// Runs one prompt with the model of [`set_up`], after `change` to its profile, and returns what
/// Halter printed and whether the run went well.
fn run_a_prompt(scratch: &Scratch, change: (&str, &str), tool_calls: ToolCalls) -> (String, bool) {
    let run = prompt_to_run(scratch, change, tool_calls)
        .output()
        .expect("halter starts");
    let mut printed = String::from_utf8_lossy(&run.stdout).into_owned();
    printed.push_str(&String::from_utf8_lossy(&run.stderr));
    (printed, run.status.success())
}

/// The command that `run_a_prompt` runs, with all that it needs in its place.
fn prompt_to_run(
    scratch: &Scratch,
    change: (&str, &str),
    tool_calls: ToolCalls,
) -> std::process::Command {
    let model = scratch.path("outside/model.gguf");
    let known = LocalFile::at(model, sha256_hex(MODEL)).expect("the setup wrote it");
    let mut list = ModelList::default();
    list.local.push(LocalModel {
        id: "example-8b".to_owned(),
        files: vec![known],
        window_tokens: 65_536,
        template: Some("of the maker".to_owned()),
        test: Some(ModelTest {
            tool_calls,
            speed: None,
        }),
    });
    let list = toml::to_string(&list).expect("it is written as Halter writes it");
    fs::write(home(scratch).join("models.toml"), list).expect("the home folder is writable");
    let profile = format!(
        "schema_version = 1\n[model]\nprovider = \"local\"\nid = \"example-8b\"\n\
         file_sha256 = \"{}\"\nwindow_tokens = 65536\nmax_output_tokens = 1000\n",
        sha256_hex(MODEL)
    );
    let profile = profile.replace(change.0, change.1);
    let profile_file = scratch.path("outside/profile.toml");
    fs::write(&profile_file, profile).expect("the scratch folder is writable");
    let policy = "[checkpoints]\nenabled = false\n[rules]\nlocal_only = true\n";
    fs::write(home(scratch).join("policy.toml"), policy).expect("the home folder is writable");
    let mut run = std::process::Command::new(env!("CARGO_BIN_EXE_halter"));
    run.args(["run", "Say hello.", "--max-cost-usd", "1", "--profile"])
        .arg(profile_file)
        .arg("--workspace")
        .arg(scratch.path("work"))
        .arg("--session-dir")
        .arg(scratch.path("outside/sessions"))
        .env("HOME", scratch.path("home"))
        .env("HALTER_HOME", home(scratch))
        .env("HALTER_BWRAP", scratch.path("outside/bwrap-with-perl"));
    run
}

/// Whether the program of this test's model runs.
fn the_program_runs(scratch: &Scratch) -> bool {
    let found = std::process::Command::new("pgrep")
        .arg("-f")
        .arg(format!("^/usr/bin/perl .*{}", socket(scratch).display()))
        .status();
    found.expect("pgrep starts").success()
}

#[test]
fn a_run_with_a_local_profile_starts_the_model_and_leaves_nothing_running() {
    let scratch = Scratch::for_a_socket();
    set_up(&scratch, "serve");
    // It costs nothing and runs here, so neither the cost cap nor the policy file stops it.
    let (printed, went_well) = run_a_prompt(&scratch, ("", ""), ToolCalls::Work);
    assert!(went_well, "{printed}");
    assert!(
        printed.contains("example-8b 65536 of the maker"),
        "{printed}"
    );
    assert!(!the_program_runs(&scratch));
}

#[test]
fn a_halter_that_is_killed_leaves_no_model_running_and_the_next_one_starts_it_again() {
    let scratch = Scratch::for_a_socket();
    set_up(&scratch, "slow");
    let mut halter = prompt_to_run(&scratch, ("", ""), ToolCalls::Work)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("halter starts");
    // Each look starts a process, so this many take a few seconds.
    let within = |done: &dyn Fn() -> bool| (0..1_000).any(|_| done());
    let started = within(&|| the_program_runs(&scratch) && socket(&scratch).exists());
    halter.kill().expect("it runs");
    halter.wait().expect("it was killed");
    assert!(started);
    assert!(within(&|| !the_program_runs(&scratch)));

    now_does(&scratch, "serve");
    let (printed, went_well) = run_a_prompt(&scratch, ("", ""), ToolCalls::Work);
    assert!(went_well, "{printed}");
}

#[test]
fn a_run_says_which_part_of_a_local_model_is_missing() {
    let scratch = Scratch::for_a_socket();
    set_up(&scratch, "serve");
    let unknown = "has no model example-9b with the file that the profile names";
    let (printed, went_well) =
        run_a_prompt(&scratch, ("example-8b", "example-9b"), ToolCalls::Work);
    assert!(!went_well && printed.contains(unknown), "{printed}");
    let checksum = sha256_hex(MODEL);
    let (printed, went_well) =
        run_a_prompt(&scratch, (&checksum, &"0".repeat(64)), ToolCalls::Work);
    assert!(
        !went_well && printed.contains("has no model example-8b"),
        "{printed}"
    );
}

#[test]
fn a_run_with_a_model_that_cannot_call_tools_says_so() {
    let scratch = Scratch::for_a_socket();
    set_up(&scratch, "serve");
    let (printed, went_well) = run_a_prompt(&scratch, ("", ""), ToolCalls::Fail);
    let told = "it made no correct tool call in Halter's test";
    assert!(!went_well && printed.contains(told), "{printed}");
    assert!(!socket(&scratch).exists());
}

/// A setup whose model was never tested and is on the list.
async fn set_up_untested(scratch: &Scratch, does: &str) -> LlamaSetup {
    let mut setup = set_up(scratch, does);
    setup.model.test = None;
    ModelList::add_local_model(&setup.home, setup.model.clone(), &clock())
        .await
        .expect("the list is written");
    setup
}

/// The test that the list has of the only model.
fn noted_test(scratch: &Scratch) -> Option<ModelTest> {
    ModelList::read(&home(scratch))
        .expect("the list is read")
        .local[0]
        .test
}

/// Tests the model, while the clock runs on for a program that loads.
async fn test(
    model: &LlamaModel<ManualClock>,
    clock: &ManualClock,
    scratch: &Scratch,
) -> Result<ModelTest, NotTested> {
    let time_goes_on = async {
        loop {
            listens(scratch).await;
            clock
                .advance_through_sleep(Duration::from_millis(200))
                .await;
        }
    };
    let tested = async {
        tokio::select! {
            test = model.test() => test,
            () = time_goes_on => unreachable!(),
        }
    };
    within_3_seconds(tested).await
}

const SPEED: ModelSpeed = ModelSpeed {
    prompt_processing: 290,
    generation: 38,
};

#[tokio::test]
async fn a_model_that_was_never_tested_is_tested_once_before_its_first_call() {
    for does in ["serve", "second try"] {
        let scratch = Scratch::for_a_socket();
        let clock = clock();
        let setup = set_up_untested(&scratch, does).await;
        let model = LlamaModel::new(setup, clock.clone());
        ask_for_tools(&model, &clock, &scratch).await.unwrap();
        let works = ModelTest {
            tool_calls: ToolCalls::Work,
            speed: Some(SPEED),
        };
        assert_eq!(noted_test(&scratch), Some(works));
        let tests = home(&scratch).join("llama.cpp/run/tests");
        let tried = fs::read_to_string(&tests).unwrap();
        ask_for_tools(&model, &clock, &scratch).await.unwrap();
        assert_eq!(model.test().await, Ok(works));
        assert_eq!(fs::read_to_string(&tests).unwrap(), tried);
    }
}

#[tokio::test]
async fn a_model_that_cannot_call_tools_answers_nothing() {
    for (does, speed) in [("no tools", Some(SPEED)), ("no template", None)] {
        let scratch = Scratch::for_a_socket();
        let clock = clock();
        let setup = set_up_untested(&scratch, does).await;
        let model = LlamaModel::new(setup, clock.clone());
        let fails = ModelTest {
            tool_calls: ToolCalls::Fail,
            speed,
        };
        assert_eq!(test(&model, &clock, &scratch).await, Ok(fails));
        assert_eq!(noted_test(&scratch), Some(fails));
        let told = stopped("it made no correct tool call in Halter's test");
        assert_eq!(ask_for_tools(&model, &clock, &scratch).await, told);
    }
}

#[tokio::test]
async fn a_failure_of_the_program_is_no_verdict_on_the_model() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let setup = set_up_untested(&scratch, "no memory").await;
    let model = LlamaModel::new(setup, clock.clone());
    let unclear = ModelTest {
        tool_calls: ToolCalls::Unclear,
        speed: None,
    };
    assert_eq!(test(&model, &clock, &scratch).await, Ok(unclear));
    ask_for_tools(&model, &clock, &scratch).await.unwrap();
}

#[tokio::test]
async fn a_request_without_tools_needs_no_test() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let setup = set_up_untested(&scratch, "no tools").await;
    let model = LlamaModel::new(setup, clock.clone());
    ask(&model, &clock, &scratch).await.unwrap();
    assert_eq!(noted_test(&scratch), None);
    test(&model, &clock, &scratch).await.unwrap();
    ask(&model, &clock, &scratch).await.unwrap();
}

#[tokio::test]
async fn a_call_waits_for_the_end_of_a_test_and_of_a_removal() {
    for holder in [LlamaSetup::TESTER, "that removes a model"] {
        let scratch = Scratch::for_a_socket();
        let clock = clock();
        let model = LlamaModel::new(set_up(&scratch, "serve"), clock.clone());
        let programs = home(&scratch).join("llama.cpp");
        fs::write(programs.join("run.session"), holder).unwrap();
        let lock = FileLock::try_take(&programs.join("run.lock")).unwrap();
        let it_ends = async {
            clock.advance_through_sleep(Duration::from_secs(1)).await;
            // Before the start of the model looks again.
            drop(lock);
        };
        let both = async { tokio::join!(Box::pin(ask(&model, &clock, &scratch)), it_ends) };
        let (reply, ()) = within_3_seconds(both).await;
        reply.unwrap();
    }
}

#[tokio::test]
async fn nothing_is_removed_and_no_model_tested_while_a_session_runs_one() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let model = LlamaModel::new(set_up(&scratch, "serve"), clock.clone());
    ask(&model, &clock, &scratch).await.unwrap();
    let untested = LlamaModel::new(set_up_untested(&scratch, "serve").await, clock.clone());
    let told = "session made-up-session runs a model, and one runs at a time";
    let tested = untested.test().await;
    assert_eq!(tested, Err(NotTested::NotNow(told.to_owned())));
    let removes = || while_no_model_runs(&home(&scratch), || "removed").unwrap();
    assert_eq!(removes(), Err("made-up-session".to_owned()));
    drop(model);
    assert_eq!(removes(), Ok("removed"));
}

#[tokio::test]
async fn a_model_that_cannot_run_has_no_test() {
    let scratch = Scratch::for_a_socket();
    let clock = clock();
    let setup = set_up_untested(&scratch, "crash").await;
    let model = LlamaModel::new(setup, clock.clone());
    let told = "it ended twice, the last time with: it is out of memory";
    let tested = test(&model, &clock, &scratch).await;
    assert_eq!(tested, Err(NotTested::DoesNotRun(told.to_owned())));
    assert_eq!(noted_test(&scratch), None);
}
