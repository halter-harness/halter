//! A model that runs on this machine, in a program that Halter starts, watches and stops.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::mem;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::file_lock::FileLock;
use halter_core::model::{
    DeltaSink, ModelClient, ModelFailure, ModelProgress, ModelReply, ModelRequest,
};
use halter_core::model_list::{LocalModel, ModelList, ModelTest, ToolCalls};
use halter_core::model_process::{ModelProcess, ModelRun};
use halter_core::model_socket::ModelSocket;
use halter_core::sandbox::session_sandbox::SandboxProgram;
use reqwest::{Client, StatusCode};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::client::socket_client;
use crate::file_check::still_the_same;
use crate::llama_program::ProgramSource;
use crate::model_trial::tried;
use crate::openai_compatible::OpenaiCompatibleModel;

/// How often the program is asked whether it has read its model.
const LOOK_AGAIN: Duration = Duration::from_millis(200);

/// How long the program may take to read its model, which can be tens of GB on a slow disk.
const LOAD_LIMIT: Duration = Duration::from_mins(10);

/// How long a program that dropped its connection has to end, before it counts as running.
const END_LIMIT: Duration = Duration::from_secs(1);

/// The folder of the running program, among those of llama.cpp.
const RUN: &str = "run";

/// What stands in the place of a session's id while a model is removed.
const REMOVER: &str = "that removes a model";

/// Why a session can't start a model while another one runs one.
const ONE_AT_A_TIME: &str = "runs a model, and one runs at a time";

/// How often a start looks whether a test or a removal has ended.
const LOCK_FREE_EVERY: Duration = Duration::from_secs(1);

/// What a failure says of a model whose test found no working tool calls.
pub const NO_TOOL_CALLS: &str = "it made no correct tool call in Halter's test";

/// The most characters of the program's last words that a failure repeats.
const MOST_WORDS: usize = 300;

/// What it takes to run a model.
#[derive(Debug, Clone)]
pub struct LlamaSetup {
    /// The model and its files, as Halter last checked them.
    pub model: LocalModel,
    /// Where the program, llama.cpp's server, comes from when it isn't there yet.
    pub program: ProgramSource,
    /// The size of the context window in tokens.
    pub window_tokens: u64,
    /// Halter's home folder, with the list that has the model. The program and the one folder it
    /// may write to are in a folder of their own there. One model runs at a time in all sessions
    /// that share this home.
    pub home: PathBuf,
    /// What builds the program's sandbox.
    pub sandbox: SandboxProgram,
    /// The session's id, which another session is told while this one has the model.
    pub session: String,
}

impl LlamaSetup {
    /// The `session` of a model that runs for its test alone. Any other start waits for the end of it.
    pub const TESTER: &str = "that tests a new model";

    /// The folder with llama.cpp and all that belongs to it.
    fn programs(&self) -> PathBuf {
        programs_in(&self.home)
    }

    /// The one folder the program may write to. It holds nothing else: each start empties it.
    fn folder(&self) -> PathBuf {
        self.programs().join(RUN)
    }

    /// Checks that the model's files are still the same, and notes their dates when they have others
    /// now.
    async fn check_files(&self, clock: &impl Clock) -> Result<(), ModelFailure> {
        let known = &self.model;
        let files = still_the_same(&known.files).await.map_err(stopped)?;
        if files != known.files {
            // Safe to drop: with the old dates the next start only reads the files again.
            let _ = ModelList::note_dates(&self.home, &files, clock).await;
        }
        Ok(())
    }

    /// Starts the program in an empty folder of its own, once no other session runs a model. It waits
    /// for the end of a test or a removal, and fails while a session runs a model.
    async fn start(&self, clock: &impl Clock) -> Result<Running, ModelFailure> {
        let folder = &self.folder();
        let failed = |error: io::Error| stopped(error.to_string());
        if let Some(parent) = folder.parent() {
            make_folder(parent).map_err(failed)?;
        }
        let lock = loop {
            let session = match take_turn(folder).map_err(failed)? {
                Ok(lock) => break lock,
                Err(session) => session,
            };
            if session != LlamaSetup::TESTER && session != REMOVER {
                return Err(stopped(format!("session {session} {ONE_AT_A_TIME}")));
            }
            clock.sleep(LOCK_FREE_EVERY).await;
        };
        fs::write(holder(folder), &self.session).map_err(failed)?;
        let program = self.program.get(&self.programs(), clock).await;
        let program = program.map_err(|error| stopped(format!("no llama.cpp: {error}")))?;
        // Last, so that as little time as possible lies between this and their use.
        self.check_files(clock).await?;
        // What an earlier run left there, its socket included.
        empty(folder).map_err(failed)?;
        let run = self.run(&program).map_err(failed)?;
        let socket = run.way_to_the_socket().map_err(failed)?;
        let model = OpenaiCompatibleModel::on_socket(&self.model.id, socket.path())
            .map_err(|error| stopped(error.to_string()))?;
        // The list of models is there, and it is nothing the program may read.
        let outside = ModelList::file_in(&self.home);
        let process = ModelProcess::start(&self.sandbox, &run, &outside, clock).await;
        Ok(Running {
            process: process.map_err(|error| stopped(error.to_string()))?,
            model,
            socket,
            is_ready: false,
            _lock: lock,
        })
    }

    /// The program with its arguments. Everything that would reach out of its sandbox or serve
    /// somebody else is off.
    fn run(&self, program: &Path) -> io::Result<ModelRun> {
        let files: Vec<PathBuf> = self.model.files.iter().map(|it| it.path.clone()).collect();
        let run = ModelRun::new(program, &files, &self.folder())?;
        let first = run.first_file().ok_or(io::ErrorKind::InvalidInput)?;
        let mut arguments: Vec<OsString> = vec!["-m".into(), first.into()];
        arguments.extend(["--host".into(), run.socket().into()]);
        arguments.extend(["--alias".into(), OsString::from(&self.model.id)]);
        arguments.extend(["-c".into(), self.window_tokens.to_string().into()]);
        // One conversation gets the whole window.
        arguments
            .extend(["--parallel", "1", "--offline", "--no-ui", "--no-slots"].map(OsString::from));
        // By itself it would keep up to 8 GB of earlier prompts beside the model. `model_fit` counts
        // this much, which keeps a short conversation while the reviewer asks.
        arguments.extend(["--cache-ram", "1024", "--ctx-checkpoints", "8"].map(OsString::from));
        if let Some(template) = &self.model.template {
            let path = run.folder().join("template.jinja");
            fs::write(&path, template)?;
            arguments.extend(["--chat-template-file".into(), path.into()]);
        }
        Ok(run.with_arguments(arguments))
    }
}

/// A model that runs on this machine.
///
/// The first call gets the program when it isn't there, checks that the files are still the ones in
/// `LlamaSetup`, starts the program and waits until it has read the model. It then runs until
/// this value is dropped, and ends with Halter however Halter ends. Calls take turns. A call that is
/// dropped before the program has started leaves that going on, so the next one waits for the rest.
///
/// When the program ends during a call, the call fails with `ConnectionLost`, and the next one
/// starts it again. When it ends once more before it gave a whole reply, the call fails with
/// `LocalModelStopped`, as it does at once when the program can't be started, a file is another one
/// or another session runs a model.
///
/// A model that was never tested is tested first, once it has been read. One that can't call tools
/// is no use to Halter, so each call to it fails with `LocalModelStopped`.
#[derive(Debug)]
pub struct LlamaModel<C> {
    setup: Arc<LlamaSetup>,
    clock: C,
    /// One permit, for the call whose turn it is.
    turns: Semaphore,
    state: Mutex<State>,
}

/// What is left from one call to the next.
#[derive(Debug, Default)]
struct State {
    running: Option<Running>,
    /// The start of the program while it goes on. It is one task at most, and ends when this is
    /// dropped.
    starting: JoinSet<Result<Running, ModelFailure>>,
    /// How often the program ended since its last whole reply.
    crashes: u32,
    /// What the test told, once there was one.
    test: Option<ModelTest>,
}

/// A program that was started.
#[derive(Debug)]
struct Running {
    process: ModelProcess,
    model: OpenaiCompatibleModel,
    /// What `model` reaches the program by.
    socket: ModelSocket,
    /// Whether it has read its model.
    is_ready: bool,
    /// Held as long as the program runs. It comes last, so the program is told to end first.
    _lock: FileLock,
}

impl<C: Clock + Clone + 'static> LlamaModel<C> {
    /// Sets up the model. Nothing is started yet.
    pub fn new(setup: LlamaSetup, clock: C) -> LlamaModel<C> {
        LlamaModel {
            state: Mutex::new(State {
                test: setup.model.test,
                ..State::default()
            }),
            setup: Arc::new(setup),
            clock,
            turns: Semaphore::new(1),
        }
    }

    /// The checksum of the model's first file, which tells it from any other.
    pub fn file_sha256(&self) -> Option<&str> {
        self.setup.model.file_sha256()
    }

    fn with_state<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        change(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Runs the test of the model where it had none, and tells what it told. It is noted in the list of
    /// models. Dropping the future stops it as it does a call.
    pub async fn test(&self) -> Result<ModelTest, NotTested> {
        let _turn = self.turns.acquire().await;
        if let Some(test) = self.known_test() {
            return Ok(test);
        }
        let (deltas, _nobody) = DeltaSink::channel();
        let mut made = self.call_in(&mut self.held(), None, &deltas).await;
        if made == Err(ModelFailure::ConnectionLost) {
            // The second end of the program tells why it ends.
            made = self.call_in(&mut self.held(), None, &deltas).await;
        }
        match (self.known_test(), made) {
            // For a model that can't call tools it fails, and the test is there all the same.
            (Some(test), _) => Ok(test),
            (None, Err(ModelFailure::LocalModelStopped { message })) => {
                Err(if message.ends_with(ONE_AT_A_TIME) {
                    NotTested::NotNow(message)
                } else {
                    NotTested::DoesNotRun(message)
                })
            }
            (None, Err(failure)) => Err(NotTested::DoesNotRun(failure.to_string())),
            (None, Ok(_)) => Err(NotTested::DoesNotRun("its test told nothing".to_owned())),
        }
    }

    fn known_test(&self) -> Option<ModelTest> {
        self.with_state(|state| state.test)
    }

    fn held(&self) -> Held<'_, C> {
        self.with_state(|state| Held {
            of: self,
            running: state.running.take(),
            starting: mem::take(&mut state.starting),
        })
    }

    /// Tests the model where it had no test, and fails when it can't call tools.
    async fn make_sure_of_tools(&self, socket: &ModelSocket) -> Result<(), ModelFailure> {
        let test = if let Some(test) = self.known_test() {
            test
        } else {
            let test = tried(&client_on(socket)?, &self.clock).await?;
            self.with_state(|state| state.test = Some(test));
            if let Some(file) = self.file_sha256() {
                // Safe to drop: without the note the next session tests it again.
                let _ = ModelList::note_test(&self.setup.home, file, test, &self.clock).await;
            }
            test
        };
        match test.tool_calls {
            ToolCalls::Work | ToolCalls::Unclear => Ok(()),
            ToolCalls::Fail => Err(stopped(NO_TOOL_CALLS.to_owned())),
        }
    }

    /// Makes the call in `held`, which has a program or gets one, or only the test when there is no
    /// `request`.
    async fn call_in(
        &self,
        held: &mut Held<'_, C>,
        request: Option<&ModelRequest>,
        deltas: &DeltaSink,
    ) -> Result<Option<ModelReply>, ModelFailure> {
        // A request without tools, such as one for a review, needs no tool call.
        let needs_tools = request.is_none_or(|request| !request.tools.is_empty());
        let told = self.known_test().map(|test| test.tool_calls);
        if needs_tools && told == Some(ToolCalls::Fail) {
            return Err(stopped(NO_TOOL_CALLS.to_owned()));
        }
        if held.running.as_ref().is_none_or(|it| !it.is_ready) {
            deltas.report_progress(ModelProgress::Loading);
        }
        if held.running.is_none() {
            held.running = Some(self.started(&mut held.starting).await?);
        }
        let running = held.running.as_mut().expect("it was started above");
        let answered = {
            let Running {
                process,
                model,
                socket,
                is_ready,
                ..
            } = running;
            let answer = async {
                if !*is_ready {
                    self.wait_until_ready(socket).await?;
                    *is_ready = true;
                }
                if needs_tools {
                    self.make_sure_of_tools(socket).await?;
                }
                match request {
                    Some(request) => model.call(request, deltas).await.map(Some),
                    None => Ok(None),
                }
            };
            tokio::select! {
                // Biased, so a whole reply counts even when the program ended right after it.
                biased;
                answer = answer => match answer {
                    Err(ModelFailure::ConnectionLost) => self.ended_soon(process).await,
                    answer => Ok(answer),
                },
                words = process.ended(&self.clock) => Err(words),
            }
        };
        match answered {
            Ok(answer) => {
                match &answer {
                    Ok(_) => self.with_state(|state| state.crashes = 0),
                    // It still runs, and would keep its memory.
                    Err(ModelFailure::LocalModelStopped { .. }) => held.running = None,
                    Err(_) => {}
                }
                answer
            }
            Err(words) => {
                held.running = None;
                Err(self.crashed(&words))
            }
        }
    }

    /// Waits for the start of the program in `starting`, which begins now when it hasn't yet.
    async fn started(
        &self,
        starting: &mut JoinSet<Result<Running, ModelFailure>>,
    ) -> Result<Running, ModelFailure> {
        if starting.is_empty() {
            let (setup, clock) = (Arc::clone(&self.setup), self.clock.clone());
            starting.spawn(async move { setup.start(&clock).await });
        }
        match starting.join_next().await {
            Some(Ok(started)) => started,
            // It ends early only with the runtime, or by a panic, which is reported already.
            Some(Err(_)) | None => Err(stopped("its start was cut off".to_owned())),
        }
    }

    /// Why the connection dropped: the last words of a program that has ended, or a lost
    /// connection to one that still runs.
    async fn ended_soon(
        &self,
        process: &mut ModelProcess,
    ) -> Result<Result<Option<ModelReply>, ModelFailure>, String> {
        tokio::select! {
            biased;
            words = process.ended(&self.clock) => Err(words),
            () = self.clock.sleep(END_LIMIT) => Ok(Err(ModelFailure::ConnectionLost)),
        }
    }

    /// Counts the end of the program and gives the failure for it.
    fn crashed(&self, words: &str) -> ModelFailure {
        self.with_state(|state| {
            state.crashes += 1;
            if state.crashes < 2 {
                return ModelFailure::ConnectionLost;
            }
            state.crashes = 0;
            let last = words.lines().rfind(|line| !line.trim().is_empty());
            let said: String = last.unwrap_or_default().chars().take(MOST_WORDS).collect();
            stopped(if said.is_empty() {
                "it ended twice and said nothing".to_owned()
            } else {
                format!("it ended twice, the last time with: {said}")
            })
        })
    }

    /// Waits until the program that listens on `socket` says that it has read its model.
    async fn wait_until_ready(&self, socket: &ModelSocket) -> Result<(), ModelFailure> {
        let client = client_on(socket)?;
        let ready = async {
            loop {
                let asked = client.get("http://localhost/health").send().await;
                if asked.is_ok_and(|answer| answer.status() == StatusCode::OK) {
                    return;
                }
                self.clock.sleep(LOOK_AGAIN).await;
            }
        };
        tokio::select! {
            () = ready => Ok(()),
            () = self.clock.sleep(LOAD_LIMIT) => {
                let minutes = LOAD_LIMIT.as_secs() / 60;
                Err(stopped(format!("it did not load within {minutes} minutes")))
            }
        }
    }
}

impl<C: Clock + Clone + 'static> ModelClient for LlamaModel<C> {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        let _turn = self.turns.acquire().await;
        let reply = self
            .call_in(&mut self.held(), Some(request), deltas)
            .await?;
        Ok(reply.expect("a request that did not fail has a reply"))
    }
}

/// The program while a call uses it. It goes back when the call ends or is dropped.
struct Held<'a, C: Clock + Clone + 'static> {
    of: &'a LlamaModel<C>,
    running: Option<Running>,
    starting: JoinSet<Result<Running, ModelFailure>>,
}

impl<C: Clock + Clone + 'static> Drop for Held<'_, C> {
    fn drop(&mut self) {
        let (running, starting) = (self.running.take(), mem::take(&mut self.starting));
        self.of.with_state(|state| {
            state.running = running;
            state.starting = starting;
        });
    }
}

/// What reaches the program over its socket.
fn client_on(socket: &ModelSocket) -> Result<Client, ModelFailure> {
    socket_client(socket.path()).map_err(|error| stopped(error.to_string()))
}

fn stopped(message: String) -> ModelFailure {
    ModelFailure::LocalModelStopped { message }
}

/// Why a model has no test, as the end of a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotTested {
    /// It could not run now, as while a session runs another model.
    NotNow(String),
    /// Its program could not start or ended.
    DoesNotRun(String),
}

/// Where a session that runs a model in `folder` says who it is.
fn holder(folder: &Path) -> PathBuf {
    folder.with_added_extension("session")
}

/// Takes the lock that every model runs under in `folder`, or gives the session that has it.
fn take_turn(folder: &Path) -> io::Result<Result<FileLock, String>> {
    let lock = FileLock::try_take(&folder.with_added_extension("lock"))?;
    // It can be missing for the moment before its session has written it.
    Ok(lock.ok_or_else(|| fs::read_to_string(holder(folder)).unwrap_or_default()))
}

/// Runs `work`, which removes a model, while no session of the Halter whose home folder is `home` runs a
/// model. One that would start a model waits for the end. Fails with the id of the session that runs one.
pub fn while_no_model_runs<T>(
    home: &Path,
    work: impl FnOnce() -> T,
) -> io::Result<Result<T, String>> {
    let programs = programs_in(home);
    make_folder(&programs)?;
    let folder = programs.join(RUN);
    let lock = match take_turn(&folder)? {
        Ok(lock) => lock,
        Err(session) => return Ok(Err(session)),
    };
    fs::write(holder(&folder), REMOVER)?;
    let done = work();
    drop(lock);
    Ok(Ok(done))
}

fn programs_in(home: &Path) -> PathBuf {
    home.join("llama.cpp")
}

fn make_folder(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// Makes `folder` new and empty.
fn empty(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        Ok(()) | Err(_) => {}
    }
    make_folder(folder)
}
