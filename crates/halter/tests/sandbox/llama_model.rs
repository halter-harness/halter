//! A model that Halter runs: started at the first call, asked over its socket, started again once
//! after a crash, and one at a time. A small perl script in the real sandbox stands in for
//! llama.cpp, and the text of the model file says what it does.
//!
//! The script needs perl in its sandbox, which only Linux's lets a test add.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::model::{Block, DeltaSink, Message, ModelClient, ModelFailure, ModelRequest};
use halter_core::sandbox::session_sandbox::SandboxProgram;
use halter_models::{LlamaModel, LlamaSetup};

use crate::support::{Scratch, clock, within_3_seconds, write_program};

/// A server for one connection at a time. It says its arguments and its template in the reply.
const SERVER: &str = r#"#!/usr/bin/perl
use strict; use Socket;
my %given = @ARGV[0..7];
open(my $file, "<", $given{"-m"}) or die "no model";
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
    my ($status, $type, $answer) = ("200 OK", "text/event-stream", "");
    if ($head =~ m{^GET /health }) {
        # Not at the first time, as while a model loads.
        $status = "503 Loading" if $asked++ == 0 || $does eq "slow";
    } else {
        die "it is out of memory\n" if $does eq "crash";
        my $said = "$given{'--alias'} $given{'-c'} $template";
        $answer = qq(data: {"model":"made-up","choices":[{"index":0,"delta":{"content":"$said"}}]}\n\n)
            . qq(data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n);
        $answer .= "data: [DONE]\n\n" unless $does eq "cut";
    }
    my $length = length $answer;
    $length += 9 if $does eq "cut";
    syswrite($client, "HTTP/1.1 $status\r\ncontent-type: $type\r\nconnection: close\r\n"
        . "content-length: $length\r\n\r\n$answer");
    close($client);
}
"#;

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

/// The model whose file says that the program `does` this.
fn set_up(scratch: &Scratch, does: &str) -> LlamaSetup {
    let program = scratch.path("outside/llama/llama-server");
    if !program.exists() {
        fs::create_dir(scratch.path("outside/llama")).expect("the scratch folder is writable");
        write_program(&program, SERVER);
    }
    let setup = LlamaSetup {
        id: "example-8b".to_owned(),
        program,
        files: vec![scratch.path("outside/model.gguf")],
        window_tokens: 65_536,
        template: None,
        folder: scratch.path("temp/run"),
        outside: scratch.path("home/.ssh/id_test"),
        sandbox: sandbox_with_perl(scratch),
        session: "made-up-session".to_owned(),
    };
    now_does(scratch, does);
    setup
}

fn now_does(scratch: &Scratch, does: &str) {
    let model = scratch.path("outside/model.gguf");
    fs::write(model, does).expect("the scratch folder is writable");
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

/// Ends when the program of this test's model listens. It has read its model file by then.
async fn listens(scratch: &Scratch) {
    while !scratch.path("temp/run/model.sock").exists() {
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
    let request = request();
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
            reply = model.call(&request, &deltas) => reply,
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
    let scratch = Scratch::new();
    let clock = clock();
    let mut setup = set_up(&scratch, "serve");
    setup.template = Some("a template".to_owned());
    // What a killed session left behind.
    fs::create_dir(&setup.folder).unwrap();
    fs::write(setup.folder.join("model.sock"), "").unwrap();
    let model = LlamaModel::new(setup, clock.clone());
    let reply = ask(&model, &clock, &scratch).await;
    assert_eq!(reply.unwrap(), "example-8b 65536 a template");
    // A new start would read this and end.
    now_does(&scratch, "broken");
    let reply = ask(&model, &clock, &scratch).await;
    assert_eq!(reply.unwrap(), "example-8b 65536 a template");
}

#[tokio::test]
async fn a_model_that_crashes_is_started_again_once() {
    let scratch = Scratch::new();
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
    let scratch = Scratch::new();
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
    let socket = scratch.path("temp/run/model.sock");
    let ended = std::process::Command::new("pkill")
        .args(["-9", "-f"])
        .arg(format!("^/usr/bin/perl .*{}", socket.display()))
        .status();
    assert!(ended.expect("pkill starts").success());
}

#[tokio::test]
async fn a_reply_that_is_cut_off_does_not_end_the_model() {
    let scratch = Scratch::new();
    let clock = clock();
    let model = LlamaModel::new(set_up(&scratch, "cut"), clock.clone());
    for _ in 0..3 {
        let given_time_to_end = clock.advance_through_sleep(Duration::from_secs(1));
        let (reply, ()) = tokio::join!(ask(&model, &clock, &scratch), given_time_to_end);
        assert_eq!(reply, Err(ModelFailure::ConnectionLost));
    }
}

#[tokio::test]
async fn one_session_at_a_time_runs_a_model() {
    let scratch = Scratch::new();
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
async fn a_model_that_does_not_load_is_given_up() {
    let scratch = Scratch::new();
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
}

#[tokio::test]
async fn a_call_that_is_dropped_while_the_model_loads_leaves_it_to_the_next() {
    let scratch = Scratch::new();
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
