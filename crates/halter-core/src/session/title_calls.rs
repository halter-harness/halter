//! Has the model write titles for the parts of the work, beside that work.

use std::future::pending;
use std::panic::resume_unwind;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use tokio::task::{JoinError, JoinSet};

use super::{Session, SessionError, in_time};
use crate::active_path::active_path;
use crate::attached_files::own_words;
use crate::changed_profile::profile_now;
use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::clock::Clock;
use crate::event::{EndReason, Entry, Line, TitleFailure};
use crate::grant::Mask;
use crate::helper::SharedModel;
use crate::model::{DeltaSink, Effort, ModelClient, ModelFailure, ModelReply, ModelRequest, Usage};
use crate::part_titles::written_titles;
use crate::profile::Prices;
use crate::rewind::checkbox_file::{NamedFiles, list_before, named_files};
use crate::steps::{Step, Steps};
use crate::title_request::{Titled, add_list, title_in, title_request};
use crate::totals::cost_usd;

/// How many steps a call for a title is about, while the prompt runs.
const STEPS_OF_A_CALL: usize = 6;

/// How long a call may take.
const TITLE_TIME: Duration = Duration::from_secs(60);

/// How long the list that the prompt names may take to read before that.
const LIST_TIME: Duration = Duration::from_secs(10);

/// The calls that write titles for the parts of the work, one at a time.
#[derive(Default)]
pub(super) struct TitleCalls {
    /// The model to ask, or none when nobody wants titles.
    pub(super) model: Option<SharedModel>,
    /// The call that runs, which ends with its line.
    running: JoinSet<Ended>,
    /// What that call is about.
    asked: Option<Asked>,
    /// The steps of the prompt that began with the line of this number, as far as they were read.
    steps: Option<(u64, Steps)>,
    /// Whether a prompt has ended whose last steps the model was not asked about.
    owes_the_rest: bool,
    /// Whether the model refuses to be asked for little thinking.
    takes_no_low_effort: bool,
}

/// How a call ended.
struct Ended {
    titled: Result<Titled, TitleFailure>,
    usage: Option<Usage>,
    at: Timestamp,
}

/// What a call is about, and what its line says of it whatever it answers.
struct Asked {
    /// Holds the tokens that the call has used so far.
    sink: Arc<DeltaSink>,
    model: String,
    prices: Option<Prices>,
    started: Timestamp,
    /// The prompt's steps up to the newest one that the model was told of, by their `seq`.
    steps: Vec<u64>,
}

impl TitleCalls {
    /// Notes that the last prompt is not the newest work any more, as another begins or the conversation
    /// goes back. What it still owed is not asked for any more.
    pub(super) fn prompt_left_behind(&mut self) {
        self.owes_the_rest = false;
    }

    /// Notes that the prompt ends for `end`. Only after work that was completed is the model asked about
    /// the last steps: a cancel, a cap and a failed call are no time to spend more.
    pub(super) fn prompt_ended(&mut self, end: &EndReason) {
        self.owes_the_rest = self.model.is_some() && *end == EndReason::Completed;
    }

    /// Waits for the call that runs to end and returns its line. It never resolves while none runs, and
    /// dropping it loses no line.
    pub(super) async fn next_line(&mut self) -> Entry {
        match self.running.join_next().await {
            Some(ended) => self.line_of(ended),
            None => pending().await,
        }
    }

    /// The line of a call that has ended already, or none when there is none now.
    pub(super) fn next_line_already(&mut self) -> Option<Entry> {
        let ended = self.running.try_join_next()?;
        Some(self.line_of(ended))
    }

    /// Stops the call that runs and returns its line, or none when none runs.
    async fn stop(&mut self, now: Timestamp) -> Option<Entry> {
        if let Some(line) = self.next_line_already() {
            return Some(line);
        }
        self.running.shutdown().await;
        let asked = self.asked.take()?;
        let usage = asked.sink.usage_seen();
        Some(asked.line(Ended {
            titled: Err(TitleFailure::Stopped),
            usage,
            at: now,
        }))
    }

    fn line_of(&mut self, ended: Result<Ended, JoinError>) -> Entry {
        // Nothing cancels the call while this value is there, so it panicked.
        let ended = ended.unwrap_or_else(|error| resume_unwind(error.into_panic()));
        if let Err(TitleFailure::ModelError {
            failure: ModelFailure::BadRequest { .. },
        }) = ended.titled
        {
            self.takes_no_low_effort = true;
        }
        let asked = self.asked.take();
        asked
            .expect("a call that runs has what it is about beside it")
            .line(ended)
    }

    fn start<C: Clock + Clone + 'static>(
        &mut self,
        model: SharedModel,
        question: Question,
        has_parts: bool,
        first: usize,
        asked: Asked,
        clock: C,
    ) {
        let sink = Arc::clone(&asked.sink);
        let steps = first..asked.steps.len();
        self.asked = Some(asked);
        self.running.spawn(async move {
            let Question { mut request, list } = question;
            if let Some((path, items)) = read(list, &clock).await {
                add_list(&mut request, &path, &items);
            }
            let answer = in_time(model.call(&request, &sink), TITLE_TIME, &clock).await;
            let reported = answer
                .as_ref()
                .and_then(|answer| answer.as_ref().ok()?.usage);
            Ended {
                titled: answered(answer, |reply| title_in(reply, steps, has_parts)),
                usage: reported.or_else(|| sink.usage_seen()),
                at: clock.now(),
            }
        });
    }
}

/// What the model is asked for a title.
struct Question {
    request: ModelRequest,
    /// The list that its request still lacks, where the prompt names one.
    list: Option<ListToRead>,
}

/// The list that the message of a prompt names, and where to read it.
struct ListToRead {
    named: NamedFiles,
    store: StoreJobs,
    /// Hides the session's credentials.
    mask: Mask,
}

/// The path of the `list` and its items. None without one, and when reading it fails or takes too long,
/// since a title can do without.
async fn read(list: Option<ListToRead>, clock: &impl Clock) -> Option<(String, Vec<String>)> {
    let list = list?;
    let read = list_before(&list.named, &list.store, &list.mask, clock);
    in_time(read, LIST_TIME, clock).await?.ok()?
}

/// What came of a call with this `answer`, or none when it took too long.
fn answered(
    answer: Option<Result<ModelReply, ModelFailure>>,
    title_in: impl FnOnce(&ModelReply) -> Option<Titled>,
) -> Result<Titled, TitleFailure> {
    match answer {
        None => Err(TitleFailure::Stopped),
        Some(Err(failure)) => Err(TitleFailure::ModelError { failure }),
        Some(Ok(reply)) => title_in(&reply).ok_or(TitleFailure::NotUsable),
    }
}

impl Asked {
    /// The line that tells how the call `ended`.
    fn line(self, ended: Ended) -> Entry {
        let (titled, failure) = match ended.titled {
            Ok(titled) => (titled, None),
            Err(failure) => (Titled::default(), Some(failure)),
        };
        let during = self.started..=ended.at;
        let cost = |usage| cost_usd(usage, self.prices.as_ref(), &during);
        Entry::PartTitled {
            model: self.model,
            through_seq: self.steps.last().copied().unwrap_or_default(),
            new_part_from: titled.new_part_from.map(|from| self.steps[from]),
            title: titled.title,
            so_far: titled.so_far,
            cost_usd: ended.usage.as_ref().and_then(cost),
            usage: ended.usage,
            failure,
        }
    }
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Asks for a title beside the work once the model was not asked about enough steps.
    pub(super) fn title_if_due(&mut self) {
        self.ask_for_a_title(STEPS_OF_A_CALL);
    }

    /// Asks for a title for the last steps of a prompt that has ended, when it still owes that.
    pub(super) fn title_the_rest(&mut self) {
        let titles = &mut self.inbox.titles;
        if titles.owes_the_rest && titles.asked.is_none() {
            titles.owes_the_rest = false;
            self.ask_for_a_title(1);
        }
    }

    /// Stops a call for a title that runs, and writes its line.
    pub(super) async fn stop_titling(&mut self) -> Result<(), SessionError> {
        match self.inbox.titles.stop(self.clock.now()).await {
            Some(line) => self.write(line).await,
            None => Ok(()),
        }
    }

    /// Starts a call for a title when `least` or more steps of the latest prompt have ended that no call
    /// was told of, unless one runs, a cap is reached or too many have failed.
    fn ask_for_a_title(&mut self, least: usize) {
        let titles = &self.inbox.titles;
        let Some(model) = titles.model.clone().filter(|_| titles.asked.is_none()) else {
            return;
        };
        let path = active_path(&self.log.lines);
        let is_start = |line: &&Line| matches!(line.entry, Entry::PromptStarted { .. });
        let Some(start) = path.iter().rposition(is_start) else {
            return;
        };
        let titles = &mut self.inbox.titles;
        let steps = titles.steps.take().filter(|(of, _)| *of == path[start].seq);
        let (_, steps) = titles.steps.insert(match steps {
            Some((of, mut steps)) => {
                steps.read_on(&path);
                (of, steps)
            }
            None => (path[start].seq, Steps::of_prompt(&path, start)),
        });
        let all = steps.all();
        let written = written_titles(&path, all);
        let Some(profile) = profile_now(&self.log.lines).filter(|_| {
            all.len() >= written.asked + least
                && !written.has_given_up()
                && all.iter().all(|step| step.ended.is_some())
        }) else {
            return;
        };
        let effort = if titles.takes_no_low_effort {
            profile.model.effort
        } else {
            Some(Effort::Low)
        };
        let most_tokens = profile.model.max_output_tokens;
        let request = title_request(most_tokens, effort, &path, start, steps, &written);
        let asked = Asked {
            sink: Arc::new(DeltaSink::channel().0),
            model: profile.model.id.clone(),
            prices: profile.price_usd_per_million_tokens.clone(),
            started: self.clock.now(),
            steps: all.iter().map(|step: &Step| step.seq).collect(),
        };
        let named = match &path[start].entry {
            Entry::PromptStarted { text, .. } => named_files(own_words(text), steps),
            _ => None,
        };
        let sandbox = self.sandbox.as_ref();
        let list = named.zip(self.checkpoints.jobs());
        let list = list.map(|(named, store)| ListToRead {
            named,
            store: store.clone(),
            mask: sandbox.map_or_else(Mask::default, |sandbox| sandbox.mask().clone()),
        });
        let question = Question { request, list };
        if self.limits.reached(&self.used()).is_none() {
            let has_parts = !written.parts.is_empty();
            let clock = self.clock.clone();
            let titles = &mut self.inbox.titles;
            titles.start(model, question, has_parts, written.told, asked, clock);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::{fs, process};

    use serde_json::{Value, json};

    use super::*;
    use crate::checkpoint_store::serve_job::StorePaths;
    use crate::checkpoint_store::store_jobs::StorePlace;
    use crate::clock::ManualClock;

    /// A session that changed a file on a prompt which names a list.
    fn worked_through_a_list() -> Vec<Line> {
        let lines = [
            json!({"type": "prompt_started", "prompt": 1, "text": "work through todo.md"}),
            json!({"type": "tool_call_started", "call_id": "call_1", "name": "shell",
                "input": {"command": "./make.sh"}, "before_sha256": null, "after_sha256": null,
                "workspace_before": "1"}),
            json!({"type": "tool_call_finished", "call_id": "call_1", "status": "completed",
                "output": "", "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0,
                "workspace_after": "2"}),
        ];
        let numbered = (0u64..).zip(lines).map(|(seq, mut line): (u64, Value)| {
            line["seq"] = json!(seq);
            line["parent"] = json!(seq.checked_sub(1));
            line["ts"] = json!("2027-01-10T09:00:00Z");
            serde_json::from_value(line).expect("it is a line")
        });
        numbered.collect()
    }

    /// The list that the prompt names, to be read from `store`.
    fn list_in(store: &Path) -> Option<ListToRead> {
        let lines = worked_through_a_list();
        let steps = Steps::of_prompt(&lines.iter().collect::<Vec<_>>(), 0);
        let stand_in = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stored_contents_stand_in.sh");
        let paths = StorePaths {
            git: "/nowhere/git".into(),
            store: store.to_owned(),
            workspace: "/nowhere/workspace".into(),
        };
        Some(ListToRead {
            named: named_files("work through todo.md", &steps)?,
            store: StoreJobs::new(StorePlace::Outside(stand_in), paths),
            mask: Mask::default(),
        })
    }

    #[tokio::test]
    async fn a_store_that_does_not_answer_holds_a_title_up_for_a_short_while_only() {
        let store = std::env::temp_dir().join(format!("halter-title-list-{}", process::id()));
        fs::create_dir_all(&store).unwrap();
        // Whoever reads this waits for a writer that never comes.
        let made = process::Command::new("mkfifo")
            .arg(store.join("contents"))
            .status();
        assert!(made.unwrap().success());
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let time_passes = async {
            clock.sleep_begins(LIST_TIME).await;
            clock.advance(LIST_TIME);
        };

        let (told, ()) = tokio::join!(read(list_in(&store), &clock), time_passes);

        fs::remove_dir_all(&store).unwrap();
        assert_eq!(told, None);
    }

    #[tokio::test]
    async fn a_call_that_has_ended_keeps_its_title_when_the_session_stops_the_calls() {
        let at = Timestamp::UNIX_EPOCH;
        let answer = Titled {
            new_part_from: Some(0),
            title: "Mend the dates".to_owned(),
            so_far: String::new(),
        };
        let mut titles = TitleCalls {
            asked: Some(Asked {
                sink: Arc::new(DeltaSink::channel().0),
                model: "example-model-1".to_owned(),
                prices: None,
                started: at,
                steps: vec![4],
            }),
            ..TitleCalls::default()
        };
        titles.running.spawn(async move {
            Ended {
                titled: Ok(answer),
                usage: None,
                at,
            }
        });
        tokio::task::yield_now().await;

        let line = titles.stop(at).await;

        let Some(Entry::PartTitled { title, failure, .. }) = line else {
            panic!("{line:?}");
        };
        assert_eq!((title.as_str(), failure), ("Mend the dates", None));
        assert!(titles.stop(at).await.is_none());
    }
}
