//! Runs what the user asks of Hugging Face beside the screen: one question, and one download.

use std::time::Duration;

use halter_core::clock::{Clock, SystemClock};
use halter_core::key_store::KeyStore;
use halter_core::model_list::{ModelList, ModelTest, ToolCalls, UnfinishedModel};
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{
    DownloadProgress, DownloadStage, FoundModels, HubError, KNOWN_PROVIDERS, Machine, ModelLink,
    ModelPage, NO_TOOL_CALLS, NotTested,
};
use jiff::Timestamp;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::halter_home::halter_home;
use crate::keep_awake::KeepAwake;
use crate::key_test::owner_of;
use crate::local_run::model_to_test;
use crate::open_models::{NoOffer, Offer, OpenModels, Wanted};
use crate::pasted_key::PastedKey;
use crate::stored_keys::stored_keys;
use crate::ui::item_lines::plain;

/// How long a search may take.
const SEARCH_WAIT: Duration = Duration::from_secs(30);

/// How far back the speed of a download is measured.
const MEASURED: Duration = Duration::from_secs(10);

/// How often the speed takes in how far the download is.
const NOTED_EVERY: Duration = Duration::from_millis(500);

/// What a page asks of Hugging Face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HubAsk {
    /// The models with these words in their names.
    Search(String),
    /// What there is to know of the model behind this link.
    Look(ModelLink, Wanted, Machine),
    /// The same of another version on a page that was read.
    LookAt(Box<ModelPage>, usize, Machine),
}

/// What a page asks of a download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DownloadAsk {
    /// To download what this offer is about.
    Begin(Box<Offer>),
    /// To go on with this one.
    GoOn(Box<UnfinishedModel>),
    /// To stop the one that runs. What is on the disk stays.
    Stop,
}

/// What came of a [`HubAsk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HubAnswer {
    Found(Result<FoundModels, HubError>),
    Looked(Result<Box<Offer>, NoOffer>),
}

/// How often a command that waits for a download says how far it is.
const TOLD_EVERY: Duration = Duration::from_millis(500);

/// What runs. Dropping it stops all of it, and a download can be gone on with later.
pub(crate) struct HubWork {
    asked: Option<Running<HubAnswer>>,
    download: Option<Download>,
}

/// A task that ends when this is dropped.
struct Running<T>(JoinHandle<T>);

/// A download beside the screen. Dropping it stops it.
pub(crate) struct Download {
    model: UnfinishedModel,
    progress: watch::Receiver<DownloadProgress>,
    /// Whether the test has begun.
    tests: watch::Receiver<bool>,
    task: Running<Result<Came, String>>,
    /// How many bytes were here at some moments of the last seconds, the oldest first.
    noted: Vec<(Timestamp, u64)>,
}

/// What is done for a model that is being downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Download(DownloadProgress),
    /// It is here, and makes its test tool call.
    Test,
}

/// A model that came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Came {
    /// What Halter calls it.
    pub(crate) id: String,
    /// What its test told, or why there was none.
    pub(crate) test: Result<ModelTest, NotTested>,
}

impl Came {
    /// What the user is told, in few words.
    pub(crate) fn in_short(&self) -> String {
        let id = &self.id;
        match &self.test {
            Ok(ModelTest {
                tool_calls: ToolCalls::Fail,
                ..
            }) => format!("{id} can't be used: {NO_TOOL_CALLS}."),
            Ok(_) => format!("{id} is ready."),
            Err(NotTested::NotNow(why)) => format!("{id} is here and not tested yet: {why}."),
            Err(NotTested::DoesNotRun(why)) => format!("{id} is here but does not run: {why}."),
        }
    }

    /// What the user is told where nothing else shows it.
    pub(crate) fn in_full(&self) -> String {
        let short = self.in_short();
        let test = match &self.test {
            Ok(ModelTest {
                tool_calls: ToolCalls::Fail,
                ..
            })
            | Err(NotTested::DoesNotRun(_)) => return short,
            Ok(ModelTest {
                speed: Some(speed), ..
            }) => format!(
                "It processes {} tokens/s of a prompt here and generates {} tokens/s.",
                speed.prompt_processing, speed.generation
            ),
            Ok(ModelTest { speed: None, .. }) => {
                "Its test did not show whether it can call tools.".to_owned()
            }
            Err(NotTested::NotNow(_)) => "Halter tests it before its first use.".to_owned(),
        };
        format!("{short} {test} /model changes to it.")
    }
}

/// How far the download is that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Loading {
    /// What Halter will call the model.
    pub(crate) id: String,
    /// The checksum of its first file.
    pub(crate) file_sha256: String,
    pub(crate) step: Step,
    /// How many bytes came each second, once that can be told.
    pub(crate) per_second: Option<u64>,
}

impl HubWork {
    pub(crate) fn new() -> HubWork {
        HubWork {
            asked: None,
            download: None,
        }
    }

    /// Asks `ask` on `runtime`, in place of what was asked before. A session with the sandbox
    /// `setting` may use a stored key.
    pub(crate) fn ask(&mut self, runtime: &Handle, setting: SandboxSetting, ask: HubAsk) {
        let models = match &ask {
            HubAsk::Search(_) => models_of(None),
            HubAsk::Look(..) | HubAsk::LookAt(..) => models_of(own_hub_key(setting).as_ref()),
        };
        self.asked = Some(Running(runtime.spawn(async move {
            match (ask, models) {
                (HubAsk::Search(words), Ok(models)) => {
                    HubAnswer::Found(models.site().search(&words, SEARCH_WAIT).await)
                }
                (HubAsk::Look(link, wanted, machine), Ok(models)) => {
                    looked(models.look(&link, wanted, &machine).await)
                }
                (HubAsk::LookAt(page, version, machine), Ok(models)) => {
                    looked(models.offer(*page, version, &machine).await)
                }
                // The site can't be asked at all, as without any certificates.
                (HubAsk::Search(_), Err(_)) => HubAnswer::Found(Err(HubError::Unreachable)),
                (HubAsk::Look(..) | HubAsk::LookAt(..), Err(_)) => {
                    looked(Err(NoOffer::Site(HubError::Unreachable)))
                }
            }
        })));
    }

    /// Stops what was asked.
    pub(crate) fn stop_asking(&mut self) {
        self.asked = None;
    }

    /// The answer, once it is there. It waits on `runtime` for a moment at most, so it can't be
    /// called from there.
    pub(crate) fn answer(&mut self, runtime: &Handle) -> Option<HubAnswer> {
        let asked = self.asked.take_if(|asked| asked.0.is_finished())?;
        asked.ended(runtime).ok()
    }

    /// Begins, goes on with or stops a download on `runtime`. Fails with a sentence for the user
    /// when it can't, as while another one runs.
    pub(crate) fn download(
        &mut self,
        runtime: &Handle,
        setting: SandboxSetting,
        ask: DownloadAsk,
    ) -> Result<(), String> {
        if ask == DownloadAsk::Stop {
            self.download = self.download.take().and_then(|it| it.stopped(runtime));
            return Ok(());
        }
        if let Some(running) = &self.download {
            return Err(format!(
                "Halter downloads one model at a time, and {} is not done.",
                running.model.id
            ));
        }
        let home = halter_home().map_err(|why| format!("Halter can't download here: {why}."))?;
        let model = match ask {
            DownloadAsk::Stop => return Ok(()),
            DownloadAsk::GoOn(model) => *model,
            DownloadAsk::Begin(offer) => {
                let list = ModelList::read(&home);
                let list = list.map_err(|why| format!("Nothing was downloaded: {why}."))?;
                offer.to_get(&list)
            }
        };
        let models = models_of(own_hub_key(setting).as_ref())?;
        self.download = Some(Download::begin(runtime, models, model));
        Ok(())
    }

    /// How far the download is at `now`, when one runs.
    pub(crate) fn loading(&mut self, now: Timestamp) -> Option<Loading> {
        self.download.as_mut().map(|download| download.loading(now))
    }

    /// The model once the download and the test have ended, or what the user is told when it did not
    /// come.
    pub(crate) fn ended(&mut self, runtime: &Handle) -> Option<Result<Came, String>> {
        let done = |download: &mut Download| download.task.0.is_finished();
        let Download { model, task, .. } = self.download.take_if(done)?;
        Some(match task.ended(runtime) {
            Ok(ended) => ended,
            Err(why) => Err(format!("The download of {} stopped: {why}.", model.id)),
        })
    }
}

impl<T> Running<T> {
    fn ended(mut self, runtime: &Handle) -> Result<T, String> {
        runtime
            .block_on(&mut self.0)
            .map_err(|stopped| stopped.to_string())
    }
}

impl<T> Drop for Running<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Download {
    /// Begins the download of `model` on `runtime`, with its test after it.
    pub(crate) fn begin(runtime: &Handle, models: OpenModels, model: UnfinishedModel) -> Download {
        let (tell, progress) = watch::channel(DownloadProgress {
            done: 0,
            total: model.files.iter().map(|file| file.bytes).sum(),
            stage: DownloadStage::Downloading,
        });
        let wanted = model.clone();
        let (begins, tests) = watch::channel(false);
        let task = runtime.spawn(async move {
            let _awake = KeepAwake::begin();
            models.get(&wanted, &SystemClock, &tell).await?;
            begins.send_replace(true);
            Ok(Came {
                test: tested(wanted.file_sha256().unwrap_or_default()).await,
                id: wanted.id,
            })
        });
        Download {
            model,
            progress,
            tests,
            task: Running(task),
            noted: Vec::new(),
        }
    }

    /// Waits for its end and `tells` how far it is until then, about twice a second.
    pub(crate) async fn watched(
        &mut self,
        clock: &impl Clock,
        mut tells: impl FnMut(&Loading),
    ) -> Result<Came, String> {
        loop {
            tells(&self.loading(clock.now()));
            tokio::select! {
                ended = &mut self.task.0 => {
                    let id = &self.model.id;
                    return ended.unwrap_or_else(|why| {
                        Err(format!("The download of {id} stopped: {why}."))
                    });
                }
                () = clock.sleep(TOLD_EVERY) => {}
            }
        }
    }

    /// What is left once the user has stopped it: nothing, or the model that is here already, without
    /// its test.
    fn stopped(self, runtime: &Handle) -> Option<Download> {
        if !*self.tests.borrow() {
            return None;
        }
        let came = Came {
            id: self.model.id.clone(),
            test: Err(NotTested::NotNow("you stopped the test".to_owned())),
        };
        Some(Download {
            task: Running(runtime.spawn(async { Ok(came) })),
            ..self
        })
    }

    fn loading(&mut self, now: Timestamp) -> Loading {
        let step = if *self.tests.borrow() {
            Step::Test
        } else {
            let progress = *self.progress.borrow();
            note(&mut self.noted, now, progress);
            Step::Download(progress)
        };
        Loading {
            id: self.model.id.clone(),
            file_sha256: self.model.file_sha256().unwrap_or_default().to_owned(),
            step,
            per_second: per_second(&self.noted),
        }
    }
}

/// Runs the model whose first file is `file_sha256`, which has come, for its test. It fails while
/// another session runs a model, and then the test waits until the model is first used.
pub(crate) async fn tested(file_sha256: &str) -> Result<ModelTest, NotTested> {
    let runs = model_to_test(file_sha256).map_err(NotTested::DoesNotRun)?;
    let test = runs.test().await;
    test.map_err(|why| match why {
        NotTested::NotNow(why) => NotTested::NotNow(plain(&why)),
        NotTested::DoesNotRun(why) => NotTested::DoesNotRun(plain(&why)),
    })
}

/// Adds how far the download is at `now` to `noted`, and drops what is too old to count. Time in
/// which no byte can come counts for nothing.
fn note(noted: &mut Vec<(Timestamp, u64)>, now: Timestamp, progress: DownloadProgress) {
    if progress.stage != DownloadStage::Downloading {
        noted.clear();
        return;
    }
    // Before the first piece is written it isn't known what an earlier download left.
    if progress.done == 0 {
        return;
    }
    // A slow download is told of only now and then, and the time between belongs to its speed.
    let is_due =
        |&(last, done): &(Timestamp, u64)| done != progress.done && since(last, now) >= NOTED_EVERY;
    if noted.last().is_none_or(is_due) {
        noted.push((now, progress.done));
    }
    let old = noted
        .iter()
        .take_while(|(then, _)| since(*then, now) > MEASURED);
    let old = old.count().min(noted.len().saturating_sub(2));
    noted.drain(..old);
}

/// How many bytes came each second between the first and the last of `noted`, or none when that is
/// less than a second.
fn per_second(noted: &[(Timestamp, u64)]) -> Option<u64> {
    let ((first, had), (last, has)) = (noted.first()?, noted.last()?);
    let milliseconds = u64::try_from(since(*first, *last).as_millis()).ok()?;
    if milliseconds < 1_000 {
        return None;
    }
    Some(has.saturating_sub(*had).saturating_mul(1_000) / milliseconds)
}

fn since(then: Timestamp, now: Timestamp) -> Duration {
    now.duration_since(then).try_into().unwrap_or_default()
}

fn looked(offer: Result<Offer, NoOffer>) -> HubAnswer {
    HubAnswer::Looked(offer.map(Box::new))
}

/// Hugging Face, with the user's `key` for it when one may be needed.
pub(crate) fn models_of(key: Option<&PastedKey>) -> Result<OpenModels, String> {
    let home = halter_home().map_err(|why| format!("Halter can't download here: {why}."))?;
    OpenModels::new(&home, key).map_err(|why| format!("Halter can't reach Hugging Face: {why}."))
}

/// The user's key for Hugging Face, where a session with the sandbox `setting` may use a stored one.
pub(crate) fn own_hub_key(setting: SandboxSetting) -> Option<PastedKey> {
    hub_key(
        |name| std::env::var(name).ok(),
        stored_keys(setting).as_ref(),
    )
}

/// The key for Hugging Face, from the environment that `variable` reads or from the `stored` ones.
fn hub_key(
    variable: impl Fn(&str) -> Option<String>,
    stored: Option<&KeyStore>,
) -> Option<PastedKey> {
    let mut known = KNOWN_PROVIDERS.iter();
    let provider = known.find(|provider| provider.catalog_id == "huggingface")?;
    let mut named = provider.key_names.iter();
    let set = named.find_map(|name| variable(name).filter(|key| !key.is_empty()));
    let stored = || {
        // Without the key a model that needs one says so.
        let key = stored?.key_of(&owner_of(provider)?).ok().flatten()?;
        Some(key.expose().to_owned())
    };
    set.or_else(stored).map(|key| PastedKey::pasted(&key))
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::model_list::ModelSpeed;
    use tokio::runtime::{Builder, Runtime};

    use super::*;
    use crate::open_models::tests::made_up_offer;

    impl HubWork {
        /// The work when Hugging Face has given `answer`, where there is one, and the download of a
        /// made-up model has `ended`.
        pub(crate) fn that_is_done(
            runtime: &Runtime,
            answer: Option<HubAnswer>,
            ended: Option<Result<Came, String>>,
        ) -> HubWork {
            let offer = made_up_offer().to_get(&ModelList::default());
            let work = HubWork {
                asked: answer.map(|answer| Running(runtime.spawn(async { answer }))),
                download: ended.map(|ended| Download {
                    model: offer,
                    progress: watch::channel(at(1, DownloadStage::Downloading)).1,
                    tests: watch::channel(false).1,
                    task: Running(runtime.spawn(async { ended })),
                    noted: Vec::new(),
                }),
            };
            // Both have ended once whatever is due on the runtime has run.
            runtime.block_on(tokio::task::yield_now());
            work
        }

        fn is_loading(&self) -> bool {
            self.download.is_some()
        }
    }

    #[test]
    fn the_key_of_the_variable_comes_before_the_stored_one() {
        let home = std::env::temp_dir().join(format!("halter-hub-key-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let store = KeyStore::in_a_file(&home);
        let key = |variable: Option<&str>| {
            let of = |name: &str| variable.filter(|_| name == "HF_TOKEN").map(str::to_owned);
            hub_key(of, Some(&store)).map(|key| key.expose().to_owned())
        };
        assert_eq!(key(None), None);
        let mut known = KNOWN_PROVIDERS.iter();
        let site = known.find(|it| it.catalog_id == "huggingface").unwrap();
        store.add(&owner_of(site).unwrap(), "hf_stored").unwrap();
        assert_eq!(key(None).as_deref(), Some("hf_stored"));
        assert_eq!(key(Some("")).as_deref(), Some("hf_stored"));
        assert_eq!(key(Some("hf_variable")).as_deref(), Some("hf_variable"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn an_answer_and_an_end_are_told_once() {
        let runtime = Builder::new_current_thread().build().unwrap();
        let answer = HubAnswer::Looked(Err(NoOffer::NoModelFile("someone/none".to_owned())));
        let mut work =
            HubWork::that_is_done(&runtime, Some(answer.clone()), Some(Ok(made_up_came())));
        assert_eq!(work.answer(runtime.handle()), Some(answer));
        assert_eq!(work.answer(runtime.handle()), None);
        assert!(work.loading(second(1)).is_some());
        let ready = Some(Ok(made_up_came()));
        assert_eq!(work.ended(runtime.handle()), ready);
        assert_eq!(work.ended(runtime.handle()), None);
        assert_eq!(work.loading(second(2)), None);

        let why = Some(Err("It stopped.".to_owned()));
        let mut work = HubWork::that_is_done(&runtime, None, Some(Err("It stopped.".to_owned())));
        assert_eq!(work.ended(runtime.handle()), why);
    }

    #[test]
    fn a_question_or_a_download_that_nobody_waits_for_stops() {
        let runtime = Builder::new_current_thread().build().unwrap();
        let (told, mut asked) = watch::channel(());
        let endless = |told: watch::Sender<()>| async move {
            told.closed().await;
            std::future::pending::<HubAnswer>().await
        };
        let mut work = HubWork::new();
        let kept = asked.clone();
        work.asked = Some(Running(runtime.spawn(endless(told))));
        drop(kept);
        work.stop_asking();
        // The sender goes with the task.
        assert!(runtime.block_on(asked.changed()).is_err());

        let ask = DownloadAsk::Begin(Box::new(made_up_offer()));
        let mut work = HubWork::that_is_done(&runtime, None, Some(Ok(made_up_came())));
        let refused = work.download(runtime.handle(), SandboxSetting::Os, ask);
        assert!(refused.unwrap_err().contains("one model at a time"));
        let stopped = work.download(runtime.handle(), SandboxSetting::Os, DownloadAsk::Stop);
        assert_eq!(stopped, Ok(()));
        assert!(!work.is_loading());
    }

    pub(crate) fn made_up_came() -> Came {
        Came {
            id: "Example-Coder-30B".to_owned(),
            test: Ok(ModelTest {
                tool_calls: ToolCalls::Work,
                speed: Some(ModelSpeed {
                    prompt_processing: 290,
                    generation: 38,
                }),
            }),
        }
    }

    #[test]
    fn a_model_that_came_says_what_its_test_told() {
        let says = |tool_calls, speed| {
            let came = Came {
                test: Ok(ModelTest { tool_calls, speed }),
                ..made_up_came()
            };
            came.in_full()
        };
        let speed = made_up_came().test.unwrap().speed;
        assert_eq!(
            says(ToolCalls::Work, speed),
            "Example-Coder-30B is ready. It processes 290 tokens/s of a prompt here and generates \
             38 tokens/s. /model changes to it."
        );
        assert_eq!(
            says(ToolCalls::Unclear, None),
            "Example-Coder-30B is ready. Its test did not show whether it can call tools. /model \
             changes to it."
        );
        let fails = "Example-Coder-30B can't be used: it made no correct tool call in Halter's \
                     test.";
        assert_eq!(says(ToolCalls::Fail, speed), fails);
        let untested = Came {
            test: Err(NotTested::NotNow("session 1 runs a model".to_owned())),
            ..made_up_came()
        };
        let broken = Came {
            test: Err(NotTested::DoesNotRun("it is out of memory".to_owned())),
            ..made_up_came()
        };
        let does_not_run = "Example-Coder-30B is here but does not run: it is out of memory.";
        assert_eq!(broken.in_full(), does_not_run);
        assert_eq!(
            untested.in_full(),
            "Example-Coder-30B is here and not tested yet: session 1 runs a model. Halter tests it \
             before its first use. /model changes to it."
        );
    }

    #[test]
    fn stopping_the_test_of_a_model_leaves_the_model() {
        let runtime = Builder::new_current_thread().build().unwrap();
        let sandbox = SandboxSetting::Os;
        let stopped = |begins: bool| {
            let mut work = HubWork::that_is_done(&runtime, None, Some(Ok(made_up_came())));
            work.download.as_mut().unwrap().tests = watch::channel(begins).1;
            work.download(runtime.handle(), sandbox, DownloadAsk::Stop)
                .unwrap();
            runtime.block_on(tokio::task::yield_now());
            work.ended(runtime.handle())
        };
        assert_eq!(stopped(false), None);
        let came = stopped(true).unwrap().unwrap();
        let by_the_user = NotTested::NotNow("you stopped the test".to_owned());
        assert_eq!(came.test, Err(by_the_user));
    }

    #[test]
    fn a_model_that_is_here_shows_its_test() {
        let runtime = Builder::new_current_thread().build().unwrap();
        let mut work = HubWork::that_is_done(&runtime, None, Some(Ok(made_up_came())));
        let step = |work: &mut HubWork| work.loading(second(1)).unwrap().step;
        assert!(matches!(step(&mut work), Step::Download(_)));
        work.download.as_mut().unwrap().tests = watch::channel(true).1;
        assert_eq!(step(&mut work), Step::Test);
    }

    pub(crate) fn made_up_loading() -> Loading {
        Loading {
            id: "Example-Coder-30B".to_owned(),
            file_sha256: "ab".repeat(32),
            step: Step::Download(at(9_200_000_000, DownloadStage::Downloading)),
            per_second: Some(35_000_000),
        }
    }

    fn at(done: u64, stage: DownloadStage) -> DownloadProgress {
        DownloadProgress {
            done,
            total: 27_500_000_000,
            stage,
        }
    }

    fn second(seconds: i64) -> Timestamp {
        Timestamp::from_second(seconds).unwrap()
    }

    #[test]
    fn the_speed_is_that_of_the_last_seconds() {
        let mut noted = Vec::new();
        let mut speed_at = |seconds, done, stage| {
            note(&mut noted, second(seconds), at(done, stage));
            per_second(&noted)
        };
        let loads = DownloadStage::Downloading;
        assert_eq!(speed_at(0, 0, loads), None);
        // What an earlier download left does not count.
        assert_eq!(speed_at(5, 5_000, loads), None);
        assert_eq!(speed_at(6, 5_100, loads), Some(100));
        assert_eq!(speed_at(7, 5_500, loads), Some(250));
        // Ten seconds count, and no more.
        assert_eq!(speed_at(16, 5_600, loads), Some(50));
        assert_eq!(speed_at(17, 5_600, loads), Some(11));
        // A slow download is as slow as the time between its last two pieces.
        assert_eq!(speed_at(56, 9_600, loads), Some(100));
        assert_eq!(speed_at(90, 9_600, loads), Some(100));
        // A wait begins the count anew.
        assert_eq!(speed_at(91, 9_600, DownloadStage::Checking), None);
        assert_eq!(speed_at(92, 10_000, loads), None);
        assert_eq!(speed_at(94, 10_100, loads), Some(50));
    }

    #[test]
    fn two_looks_at_the_same_moment_count_once() {
        let mut noted = Vec::new();
        note(&mut noted, second(1), at(100, DownloadStage::Downloading));
        note(&mut noted, second(1), at(200, DownloadStage::Downloading));
        assert_eq!(noted, [(second(1), 100)]);
    }
}
