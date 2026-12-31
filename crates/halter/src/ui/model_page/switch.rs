//! The question when a session with a conversation goes on with another model: what becomes of the
//! conversation.

use std::ops::Range;

use halter_core::active_path::active_path;
use halter_core::changed_profile::profile_now;
use halter_core::clearing::batch_after_too_long;
use halter_core::duration_words::duration;
use halter_core::event::{Entry, Line as RecordLine};
use halter_core::receipt::{Receipt, RewindKind};
use halter_core::request_estimate::conversation_tokens;
use halter_core::rewind::{RewindRefused, RewindTo, untouched_text};
use halter_core::rewind_plan::Include;
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::job_numbers::job_numbers;
use crate::model_choices::Picked;
use crate::ui::gate_question::{SETTLE, settled};
use crate::ui::item_lines::{MARGIN, TEXT_START, cost_of, dollars, plain, token_count, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::listed_jobs::running_jobs;
use crate::ui::model_page::{Drawn, filled};
use crate::ui::theme::{Theme, marks};

/// The bytes of old output that count as one token, as Halter estimates when it clears some.
const BYTES_PER_TOKEN: u64 = 4;

/// The most characters of a model's name that the line of keys has room for.
const LONGEST_NAME: usize = 16;

/// The question, while it is on the screen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SwitchPage {
    /// The model the session is to go on with.
    picked: Box<Picked>,
    /// The id of the one it has.
    before: String,
    /// How long the conversation is, when that is known.
    tokens: Option<u64>,
    /// How much of it leaves the model's view first, when the whole of it is too long.
    leaves: Option<u64>,
    choices: Vec<Choice>,
    chosen: usize,
    /// The last prompt, which can be tried again.
    last: Option<LastPrompt>,
    /// The background jobs that run, which every choice stops.
    jobs: Vec<u32>,
    /// When the question came up, which its prices are for.
    asked_at: Timestamp,
    /// Since when it is in sight.
    shown_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Keep,
    TryAgain,
    NewSession,
}

#[derive(Debug, Clone, PartialEq)]
struct LastPrompt {
    /// The rewind that takes it back.
    to: RewindTo,
    turns: usize,
    undoes: Undoes,
}

/// What a rewind of the last prompt would do to the user's files.
#[derive(Debug, Clone, PartialEq)]
enum Undoes {
    /// The session was not asked yet.
    NotAsked,
    /// It has not answered yet.
    Asked,
    Would(Box<Receipt>),
    Cannot(RewindRefused),
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Asked {
    /// Nothing.
    Nothing,
    /// To stay with the model of now.
    Stay,
    /// To go on with the whole conversation.
    Keep(Box<Picked>),
    /// To do this rewind first.
    TryAgain(Box<Picked>, RewindTo),
    /// To start a new session on the model.
    NewSession(Box<Picked>),
}

impl SwitchPage {
    /// The question that comes up `now` for the session with the record `lines` that is to go on with
    /// `picked`, or `picked` itself when there is no conversation to ask about.
    pub(crate) fn about(
        picked: Box<Picked>,
        lines: &[RecordLine],
        now: Timestamp,
    ) -> Result<SwitchPage, Box<Picked>> {
        let (Some(last), Some(before)) = (last_prompt(lines), profile_now(lines)) else {
            return Err(picked);
        };
        let tokens = conversation_tokens(lines);
        let leaves = picked
            .compacts(lines)
            .map(|compaction| compaction.bytes_removed / BYTES_PER_TOKEN);
        let stays = tokens.map(|tokens| tokens.saturating_sub(leaves.unwrap_or(0)));
        let fits = stays.is_none_or(|tokens| fits(tokens, &picked, lines));
        let choices = if fits {
            vec![Choice::Keep, Choice::TryAgain]
        } else {
            vec![Choice::NewSession]
        };
        Ok(SwitchPage {
            picked,
            before: plain(&before.model.id),
            tokens,
            leaves,
            choices,
            chosen: 0,
            last: fits.then_some(last),
            jobs: running_jobs(lines),
            asked_at: now,
            shown_at: None,
        })
    }

    /// The rewind to ask the session about, once.
    pub(crate) fn asks_about(&mut self) -> Option<RewindTo> {
        let last = self.last.as_mut()?;
        if last.undoes != Undoes::NotAsked {
            return None;
        }
        last.undoes = Undoes::Asked;
        Some(last.to)
    }

    /// Takes in what the rewind `to` would do.
    pub(crate) fn would(&mut self, to: RewindTo, receipt: Box<Receipt>) {
        if let Some(last) = self.last.as_mut().filter(|last| last.to == to) {
            last.undoes = Undoes::Would(receipt);
        }
    }

    /// Takes in why the rewind `to` can't be done.
    pub(crate) fn cannot(&mut self, to: RewindTo, why: RewindRefused) {
        if let Some(last) = self.last.as_mut().filter(|last| last.to == to) {
            last.undoes = Undoes::Cannot(why);
        }
    }

    pub(crate) fn drawn_at(&mut self, now: Timestamp) {
        self.shown_at.get_or_insert(now);
    }

    /// Whether the page takes a key pressed at `now`. An answer waits until the question has been
    /// in sight a moment, since the key before it was the same one.
    pub(crate) fn takes_key_at(&self, code: KeyCode, now: Timestamp) -> bool {
        code != KeyCode::Enter || settled(self.shown_at, SETTLE, now)
    }

    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        match code {
            KeyCode::Esc => return Asked::Stay,
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => self.chosen = (self.chosen + 1).min(self.choices.len() - 1),
            KeyCode::Enter => return self.answer(),
            _ => {}
        }
        Asked::Nothing
    }

    fn answer(&self) -> Asked {
        let picked = self.picked.clone();
        match self.choices.get(self.chosen) {
            Some(Choice::Keep) => Asked::Keep(picked),
            Some(Choice::NewSession) => Asked::NewSession(picked),
            Some(Choice::TryAgain) => {
                let rewind = self.last.as_ref().and_then(LastPrompt::rewind);
                rewind.map_or(Asked::Nothing, |to| Asked::TryAgain(picked, to))
            }
            None => Asked::Nothing,
        }
    }

    /// The keys that act on the page.
    pub(crate) fn keys(&self, send: &str) -> Vec<KeyHint> {
        let mut keys = Vec::new();
        if self.answer() != Asked::Nothing {
            keys.push(KeyHint::new(send, "do this"));
        }
        if self.choices.len() > 1 {
            keys.push(KeyHint::new("↑ ↓", "choose"));
        }
        keys
    }

    /// What the escape key does.
    pub(crate) fn escape(&self) -> String {
        // A longer name could push the rest of the line out of a narrow window.
        if self.before.chars().count() > LONGEST_NAME {
            "stay with this model".to_owned()
        } else {
            format!("stay with {}", self.before)
        }
    }

    /// The page's lines for a window `width` columns wide with few rows, in fewer words and without
    /// empty rows. The rest as in `lines`.
    pub(crate) fn tight_lines(
        &self,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Range<usize>, usize) {
        let mut page = Drawn {
            lines: Vec::new(),
            chosen: 0..0,
            width,
            theme,
        };
        page.bold(&format!("Switch to {}?", self.after()));
        page.sentence(&self.short_length());
        let first = page.lines.len();
        for (index, choice) in self.choices.iter().enumerate() {
            let is_chosen = index == self.chosen;
            page.choice(choice.name(), is_chosen);
            if is_chosen && (*choice != Choice::Keep || !self.jobs.is_empty()) {
                page.sentence(&self.explained(*choice));
                page.chosen.end = page.lines.len();
            }
        }
        (page.lines, page.chosen, first)
    }

    /// How long the conversation is and what the next request costs, in few words.
    fn short_length(&self) -> String {
        let count = self.tokens.map_or_else(
            || "The conversation".to_owned(),
            |tokens| format!("{} tokens", token_count(tokens)),
        );
        if self.choices == [Choice::NewSession] {
            let window = self.picked.window_tokens.map(token_count);
            return format!(
                "{count} don't fit its {} context window.",
                window.unwrap_or_default()
            );
        }
        let next = match (self.price(), self.sent()) {
            (Some(price), Some(tokens)) if price > 0.0 => {
                let cost = dollars(cost_of(tokens, price));
                format!(". The next request costs about {cost}")
            }
            (Some(price), None) if price > 0.0 => ". The next request costs more".to_owned(),
            (Some(_), _) => String::new(),
            (None, _) => ", and Halter doesn't know its prices".to_owned(),
        };
        let is = if self.tokens.is_some() { "," } else { " is" };
        format!("{count}{is} not cached yet{next}.")
    }

    /// How much of the conversation the next request holds, when that is known.
    fn sent(&self) -> Option<u64> {
        let leaves = self.leaves.unwrap_or(0);
        self.tokens.map(|tokens| tokens.saturating_sub(leaves))
    }

    /// What it costs per million tokens to read what is in no cache yet.
    fn price(&self) -> Option<f64> {
        let prices = self.picked.prices.as_ref()?;
        let prices = prices.for_a_call(self.sent().unwrap_or(0), &(self.asked_at..=self.asked_at));
        // A provider that charges nothing extra for a write may list no price for it.
        Some(prices.input.max(prices.cache_write))
    }

    /// The page's lines for a window `width` columns wide, which of them are the chosen one's, and
    /// where the choices begin.
    pub(crate) fn lines(
        &self,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Range<usize>, usize) {
        let mut page = Drawn {
            lines: Vec::new(),
            chosen: 0..0,
            width,
            theme,
        };
        page.title(&format!("Switch to {}?", self.after()));
        page.sentence(&self.length());
        page.gap(2);
        let first = page.lines.len();
        for (index, choice) in self.choices.iter().enumerate() {
            if index > 0 {
                page.gap(1);
            }
            page.choice(choice.name(), index == self.chosen);
            page.sentence(&self.explained(*choice));
            if index == self.chosen {
                page.chosen.end = page.lines.len();
            }
        }
        if self.choices.contains(&Choice::TryAgain) {
            page.gap(2);
            page.sentence(&format!(
                "If {} got stuck, rewinding usually works better. A stronger model does worse with \
                 a weaker model's failed attempts in its context.",
                self.before
            ));
        }
        (page.lines, page.chosen, first)
    }

    fn after(&self) -> String {
        plain(&self.picked.profile.model.id)
    }

    /// How long the conversation is, and what reading it costs the new model.
    fn length(&self) -> String {
        let after = self.after();
        let count = self
            .tokens
            .map(|tokens| format!("The conversation is {} tokens.", token_count(tokens)));
        if self.choices == [Choice::NewSession] {
            let window = self.picked.window_tokens.map(token_count);
            return format!(
                "{} {after} has a context window of {}, so it doesn't fit, even without old \
                 command output.",
                count.unwrap_or_default(),
                window.unwrap_or_default()
            );
        }
        let next = match (self.price(), self.sent()) {
            (Some(price), tokens) if price <= 0.0 => {
                let reads = self
                    .picked
                    .speed
                    .map(|speed| speed.prompt_processing.max(1));
                match tokens.zip(reads) {
                    Some((tokens, reads)) => format!(
                        ", so the next request takes about {} longer. It costs nothing",
                        duration(tokens.div_ceil(reads))
                    ),
                    None => ", so the next request takes longer. It costs nothing".to_owned(),
                }
            }
            (Some(price), Some(tokens)) => format!(
                ", so the next request costs about {}",
                dollars(cost_of(tokens, price))
            ),
            (Some(_), None) => ", so the next request costs more".to_owned(),
            (None, _) => ", and Halter doesn't know its prices".to_owned(),
        };
        let cache = format!("None of it is in {after}'s prompt cache yet{next}.");
        let later = "Later requests hit the cache again.";
        match count {
            Some(count) => format!("{count} {cache} {later}"),
            None => {
                format!("{cache} {later}").replacen("None of it", "None of the conversation", 1)
            }
        }
    }

    fn explained(&self, choice: Choice) -> String {
        let words = self.explained_without_jobs(choice);
        let does_nothing = choice == Choice::TryAgain
            && self
                .last
                .as_ref()
                .is_none_or(|last| last.rewind().is_none());
        if self.jobs.is_empty() || does_nothing {
            return words;
        }
        // Halter opens the session again for another model, and no job outlives that.
        format!("{words} Halter stops {} first.", job_numbers(&self.jobs))
    }

    fn explained_without_jobs(&self, choice: Choice) -> String {
        match (choice, &self.last) {
            (Choice::Keep, _) if self.leaves.is_some() => format!(
                "All of it is too long for {after}. A digest takes the place of the older turns, and \
                 {after} reads your messages and the newest turns in full.",
                after = self.after()
            ),
            (Choice::Keep, _) => format!(
                "{} continues from here with the full context.",
                self.after()
            ),
            (Choice::TryAgain, Some(last)) => last.words(),
            (Choice::TryAgain, None) => String::new(),
            (Choice::NewSession, _) => {
                "This session stays saved, and /resume opens it again.".to_owned()
            }
        }
    }
}

impl Choice {
    fn name(self) -> &'static str {
        match self {
            Choice::Keep => "Keep the conversation",
            Choice::TryAgain => "Rewind the last prompt and try it again",
            Choice::NewSession => "Start a new session on it",
        }
    }
}

impl LastPrompt {
    /// The rewind to do, which leaves the files where they can't be put back. None while the
    /// session has not said what it would do.
    fn rewind(&self) -> Option<RewindTo> {
        let kind = match &self.undoes {
            Undoes::Would(receipt) if receipt.files_untouched.is_none() => {
                RewindKind::FilesAndConversation
            }
            Undoes::Would(_) | Undoes::Cannot(RewindRefused::Files(_)) => RewindKind::Conversation,
            Undoes::Cannot(RewindRefused::NotATarget(_) | RewindRefused::OlderRecord)
            | Undoes::NotAsked
            | Undoes::Asked => return None,
        };
        Some(RewindTo { kind, ..self.to })
    }

    /// What the rewind undoes.
    fn words(&self) -> String {
        let turns = match self.turns {
            1 => "its 1 turn".to_owned(),
            turns => format!("its {turns} turns"),
        };
        let back =
            "The prompt goes back in the writing area, where you can edit it before sending.";
        let receipt = match &self.undoes {
            Undoes::NotAsked | Undoes::Asked => {
                return "Working out what this would change …".to_owned();
            }
            Undoes::Cannot(RewindRefused::Files(why)) => {
                return format!(
                    "Undoes {turns}. Your files stay as they are, since {}. {back}",
                    untouched_text(why)
                );
            }
            Undoes::Cannot(why) => return format!("Halter can't do this here: {why}."),
            Undoes::Would(receipt) => receipt,
        };
        let files = receipt.restored.len() as u64 + receipt.more_restored;
        let left = receipt.left_alone.len() as u64 + receipt.more_left_alone;
        let files = match (&receipt.files_untouched, files) {
            (Some(why), _) => {
                let why = untouched_text(why);
                format!(". Your files stay as they are, since {why}")
            }
            (None, 0) => ". There are no files to restore".to_owned(),
            (None, 1) => " and its changes to 1 file".to_owned(),
            (None, files) => format!(" and its changes to {files} files"),
        };
        let left = match left {
            0 => String::new(),
            1 => " 1 file stays as it is, and /rewind says why.".to_owned(),
            left => format!(" {left} files stay as they are, and /rewind says why."),
        };
        format!("Undoes {turns}{files}.{left} {back}")
    }
}

impl Drawn<'_> {
    /// The name of a choice, with the mark and the fill on the `chosen` one.
    fn choice(&mut self, name: &str, chosen: bool) {
        let theme = self.theme;
        let from = self.lines.len();
        for (index, row) in wrap(name, self.room()).into_iter().enumerate() {
            let mark = if chosen && index == 0 {
                marks::CHOSEN
            } else {
                " "
            };
            let mut line = Line::from(vec![
                Span::raw(" ".repeat(MARGIN)),
                Span::styled(mark, Style::new().fg(theme.amber)),
                Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
                Span::raw(row),
            ]);
            if chosen {
                line = filled(line, self.width).style(
                    Style::new()
                        .bg(theme.chosen_fill)
                        .add_modifier(Modifier::BOLD),
                );
            }
            self.lines.push(line);
        }
        if chosen {
            self.chosen = from..self.lines.len();
        }
    }
}

/// The last prompt of the conversation in `lines`, or none when there is none.
fn last_prompt(lines: &[RecordLine]) -> Option<LastPrompt> {
    let path = active_path(lines);
    let at = path
        .iter()
        .rposition(|line| matches!(line.entry, Entry::PromptStarted { .. }))?;
    let turns = path[at..]
        .iter()
        .filter(|line| matches!(line.entry, Entry::AssistantMessage { .. }));
    Some(LastPrompt {
        to: RewindTo {
            target: path[at].parent?,
            kind: RewindKind::FilesAndConversation,
            include: Include::default(),
        },
        turns: turns.count(),
        undoes: Undoes::NotAsked,
    })
}

/// Whether a conversation of `tokens` in `lines` has room in the window of `picked` beside its
/// longest reply, once Halter has cleared the old output it can.
fn fits(tokens: u64, picked: &Picked, lines: &[RecordLine]) -> bool {
    let Some(window) = picked.window_tokens else {
        return true;
    };
    let reply = u64::from(picked.profile.model.max_output_tokens).min(window / 4);
    let settings = picked.profile.context;
    let cleared = settings
        .and_then(|settings| batch_after_too_long(lines, &settings))
        .map_or(0, |batch| batch.bytes / BYTES_PER_TOKEN);
    tokens.saturating_sub(cleared) <= window.saturating_sub(reply)
}

#[cfg(test)]
mod tests {
    use halter_core::model_list::ModelSpeed;
    use halter_core::profile::{ContextSettings, Prices};
    use halter_core::receipt::FilesUntouched;
    use halter_core::session::Event;
    use serde_json::json;

    use halter_core::profile::LongPromptPrices;

    use super::*;
    use crate::model_choices::PickedFor;
    use crate::model_choices::tests::made_up_choices;
    use crate::ui::sample::{a_long_conversation, call_finished, reply_with_calls, turn_started};
    use crate::ui::sample::{changed_to, prompt_ended, prompt_started, reply, session_started};

    /// The lines of a session with one prompt, whose last call held and gave `tokens` and 180 more.
    fn record(tokens: u64) -> Vec<RecordLine> {
        let model = &made_up_choices().used[0].profile;
        [
            session_started(),
            changed_to(1, "00:00.000", model),
            prompt_started(2, "00:00.000", "go"),
            turn_started(3, "00:00.010"),
            reply(4, "00:04.000", "Done.", tokens),
            prompt_ended(5, "00:05.000"),
        ]
        .into_iter()
        .map(|event| match event {
            Event::Recorded(line) => line,
            _ => unreachable!("the made-up events are recorded lines"),
        })
        .collect()
    }

    fn picked() -> Box<Picked> {
        let choices = made_up_choices();
        let choice = &choices.providers[0].models[0];
        Box::new(Picked {
            prices: None,
            window_tokens: None,
            ..choice.picked(PickedFor::NewSessionsToo)
        })
    }

    fn page(picked: Box<Picked>, lines: &[RecordLine]) -> SwitchPage {
        SwitchPage::about(picked, lines, Timestamp::UNIX_EPOCH).unwrap()
    }

    #[test]
    fn a_small_window_gets_the_same_facts_in_fewer_words() {
        let mut picked = picked();
        for (input, says) in [
            (
                Some(1.0),
                "10K tokens, not cached yet. The next request costs about $0.0100.",
            ),
            (Some(0.0), "10K tokens, not cached yet."),
            (
                None,
                "10K tokens, not cached yet, and Halter doesn't know its prices.",
            ),
        ] {
            picked.prices = input.map(|input| Prices {
                input,
                output: 9.0,
                cache_read: 0.1,
                cache_write: 0.0,
                long_prompts: Vec::new(),
                peak_hours: Vec::new(),
            });
            assert_eq!(page(picked.clone(), &record(9_820)).short_length(), says);
        }
        for (input, says) in [
            (
                1.0,
                "The conversation is not cached yet. The next request costs more.",
            ),
            (0.0, "The conversation is not cached yet."),
        ] {
            picked
                .prices
                .get_or_insert(Prices {
                    input,
                    output: 9.0,
                    cache_read: 0.1,
                    cache_write: 0.0,
                    long_prompts: Vec::new(),
                    peak_hours: Vec::new(),
                })
                .input = input;
            assert_eq!(page(picked.clone(), &record(0)[..3]).short_length(), says);
        }
        picked.window_tokens = Some(2_000);
        let words = page(picked, &record(9_820)).short_length();
        assert_eq!(words, "10K tokens don't fit its 2K context window.");
    }

    #[test]
    fn each_choice_says_which_jobs_it_stops() {
        let mut lines = record(0);
        let mut job = lines.last().unwrap().clone();
        job.entry = Entry::JobStarted {
            job: 2,
            call_id: "call_1".to_owned(),
            command: "npm run dev".to_owned(),
            ports: Vec::new(),
            output_file: "outputs/job-2.txt".to_owned(),
            workspace_before: None,
        };
        lines.push(job);
        let mut page = page(picked(), &lines);
        let stops = " Halter stops job 2 first.";
        assert!(page.explained(Choice::Keep).ends_with(stops));
        assert!(page.explained(Choice::NewSession).ends_with(stops));
        assert!(!page.explained(Choice::TryAgain).contains("job 2"));
        let to = page.asks_about().unwrap();
        page.cannot(to, RewindRefused::Files(FilesUntouched::SnapshotGone));
        assert!(page.explained(Choice::TryAgain).ends_with(stops));
        page.cannot(to, RewindRefused::OlderRecord);
        assert!(!page.explained(Choice::TryAgain).contains("job 2"));
        let (tight, _, _) = page.tight_lines(200, &crate::ui::theme::DARK);
        let tight: Vec<String> = tight.iter().map(ToString::to_string).collect();
        assert!(tight.join("\n").contains(stops), "{tight:?}");
    }

    #[test]
    fn a_conversation_that_is_too_long_can_go_on_from_a_digest_when_the_rest_fits() {
        let events = [
            session_started(),
            changed_to(1, "00:00.000", &made_up_choices().used[0].profile),
        ];
        let events = events.into_iter().chain(a_long_conversation());
        let lines: Vec<RecordLine> = events
            .map(|event| match event {
                Event::Recorded(line) => line,
                _ => unreachable!("the made-up events are recorded lines"),
            })
            .collect();
        let with_a_window_of = |tokens: u64| {
            let mut picked = picked();
            picked.window_tokens = Some(tokens);
            picked.profile.model.window_tokens = None;
            picked.profile.compaction = None;
            picked.profile.model.max_output_tokens = 1_000;
            picked.prices = Some(Prices {
                input: 1.0,
                output: 9.0,
                cache_read: 0.1,
                cache_write: 0.0,
                long_prompts: Vec::new(),
                peak_hours: Vec::new(),
            });
            page(picked, &lines)
        };
        let compacted = with_a_window_of(50_000);
        assert_eq!(compacted.choices, [Choice::Keep, Choice::TryAgain]);
        let words = compacted.explained(Choice::Keep);
        assert!(words.contains("A digest takes the place"), "{words}");
        // 75,180 tokens, of which two replies of 25,000 leave.
        let short = compacted.short_length();
        assert_eq!(
            short,
            "75.2K tokens, not cached yet. The next request costs about $0.0252."
        );
        assert!(compacted.length().contains("about $0.0252"));

        let whole = with_a_window_of(200_000);
        assert_eq!(whole.leaves, None);
        assert!(whole.explained(Choice::Keep).contains("the full context"));
        // The newest turn alone has no room, or compaction is off for a window this small.
        assert_eq!(with_a_window_of(26_000).choices, [Choice::NewSession]);
    }

    #[test]
    fn a_session_with_no_prompt_has_nothing_to_ask_about() {
        let asked = SwitchPage::about(picked(), &record(0)[..2], Timestamp::UNIX_EPOCH);
        assert_eq!(asked, Err(picked()));
    }

    #[test]
    fn a_conversation_fits_beside_the_longest_reply_or_not_at_all() {
        let mut picked = picked();
        picked.profile.model.max_output_tokens = 1_000;
        for (window, choices) in [
            (10_999, vec![Choice::NewSession]),
            (11_000, vec![Choice::Keep, Choice::TryAgain]),
        ] {
            picked.window_tokens = Some(window);
            let page = page(picked.clone(), &record(9_820));
            assert_eq!(page.choices, choices, "{window}");
        }
        // A reply is held to a quarter of the window.
        picked.profile.model.max_output_tokens = 1_000_000;
        for (window, choices) in [(13_332, 1), (13_334, 2)] {
            picked.window_tokens = Some(window);
            let page = page(picked.clone(), &record(9_820));
            assert_eq!(page.choices.len(), choices, "{window}");
        }
    }

    #[test]
    fn old_output_that_can_be_cleared_takes_no_room() {
        let mut lines = record(9_820);
        let last = [
            reply_with_calls(4, "00:01.000", "", &[("c1", "shell", json!({}))]),
            call_finished(
                5,
                "00:02.000",
                "c1",
                "completed",
                &"a".repeat(4_003),
                Some(0),
                Some(1),
            ),
            turn_started(6, "00:02.000"),
            reply(7, "00:04.000", "Done.", 9_820),
        ];
        lines.truncate(4);
        lines.extend(last.into_iter().filter_map(|event| match event {
            Event::Recorded(line) => Some(line),
            _ => None,
        }));
        let mut picked = picked();
        picked.profile.model.max_output_tokens = 1_000;
        picked.profile.context = Some(ContextSettings {
            clear_at_tokens: 9_000,
            keep_results: 0,
            clear_at_least_tokens: 1,
        });
        for (window, choices) in [(9_999, 1), (10_000, 2)] {
            picked.window_tokens = Some(window);
            let page = page(picked.clone(), &lines);
            assert_eq!(page.choices.len(), choices, "{window}");
        }
    }

    #[test]
    fn the_chosen_answer_is_kept_in_sight_with_what_it_does() {
        let mut page = page(picked(), &record(0));
        for (key, name, says) in [
            (
                KeyCode::Up,
                Choice::Keep.name(),
                page.explained(Choice::Keep),
            ),
            (
                KeyCode::Down,
                Choice::TryAgain.name(),
                page.explained(Choice::TryAgain),
            ),
        ] {
            page.take_key(key);
            let (lines, chosen, _) = page.lines(400, &crate::ui::theme::DARK);
            let text =
                |line: &Line<'_>| line.spans.iter().map(|it| &*it.content).collect::<String>();
            let kept: Vec<_> = lines[chosen].iter().map(text).collect();
            assert_eq!(kept.len(), 2, "{kept:?}");
            assert!(kept[0].contains(name), "{kept:?}");
            assert!(kept[1].contains(&says), "{kept:?}");
        }
    }

    #[test]
    fn the_cost_of_the_next_request_is_the_dearest_way_to_read_it() {
        let prices = |input, cache_write| {
            Some(Prices {
                input,
                output: 9.0,
                cache_read: 0.1,
                cache_write,
                long_prompts: Vec::new(),
                peak_hours: Vec::new(),
            })
        };
        let mut picked = picked();
        for (known, says) in [
            (prices(1.0, 0.0), "so the next request costs about $0.0100."),
            (prices(1.0, 2.0), "so the next request costs about $0.0200."),
            (prices(0.0, 0.0), "takes longer. It costs nothing."),
            (None, "and Halter doesn't know its prices."),
        ] {
            picked.prices = known;
            let words = page(picked.clone(), &record(9_820)).length();
            assert!(
                words.starts_with("The conversation is 10K tokens. None"),
                "{words}"
            );
            assert!(words.contains(says), "{words}");
        }
        // 9,820 tokens and the reply's 180 are past the length from which others count.
        picked.prices = prices(1.0, 2.0);
        let known = picked.prices.as_mut().unwrap();
        known.long_prompts.push(LongPromptPrices {
            over_tokens: 9_999,
            input: 3.0,
            output: 9.0,
            cache_read: 0.1,
            cache_write: 0.0,
        });
        let words = page(picked.clone(), &record(9_820)).length();
        assert!(words.contains("costs about $0.0300."), "{words}");
        // 9,820 tokens and the last reply at 290 tokens/s, rounded up.
        picked.prices = prices(0.0, 0.0);
        picked.speed = Some(ModelSpeed {
            prompt_processing: 290,
            generation: 38,
        });
        let words = page(picked.clone(), &record(9_820)).length();
        assert!(
            words.contains("takes about 35s longer. It costs nothing."),
            "{words}"
        );
        // No reply says how long a conversation is that never got one.
        picked.prices = prices(1.0, 0.0);
        let words = page(picked, &record(0)[..3]).length();
        assert!(
            words.starts_with("None of the conversation is in"),
            "{words}"
        );
        assert!(words.contains("so the next request costs more."), "{words}");
    }

    #[test]
    fn the_rewind_leaves_files_that_cannot_be_put_back_and_says_why() {
        let gone = FilesUntouched::SnapshotGone;
        let kept = Receipt {
            files_untouched: Some(gone.clone()),
            ..Receipt::default()
        };
        let changed = Receipt {
            more_restored: 2,
            more_left_alone: 1,
            ..Receipt::default()
        };
        let whole = Some(RewindKind::FilesAndConversation);
        let conversation = Some(RewindKind::Conversation);
        for (answer, kind, says) in [
            (
                Ok(Receipt::default()),
                whole,
                "Undoes its 1 turn. There are no files",
            ),
            (
                Ok(changed),
                whole,
                "and its changes to 2 files. 1 file stays as it is",
            ),
            (
                Ok(kept),
                conversation,
                "1 turn. Your files stay as they are, since",
            ),
            (
                Err(RewindRefused::Files(gone)),
                conversation,
                "Your files stay as they are, since",
            ),
            (
                Err(RewindRefused::OlderRecord),
                None,
                "Halter can't do this here: ",
            ),
        ] {
            let mut page = page(picked(), &record(0));
            page.take_key(KeyCode::Down);
            let to = page.asks_about().unwrap();
            assert_eq!(page.asks_about(), None);
            let other = RewindTo {
                target: to.target + 1,
                ..to
            };
            page.would(other, Box::default());
            page.cannot(other, RewindRefused::OlderRecord);
            assert_eq!(page.take_key(KeyCode::Enter), Asked::Nothing);
            assert_eq!(page.keys("return").len(), 1, "return does nothing yet");
            match answer {
                Ok(receipt) => page.would(to, Box::new(receipt)),
                Err(why) => page.cannot(to, why),
            }
            let last = page.last.as_ref().unwrap();
            assert!(last.words().contains(says), "{}", last.words());
            let asked = match page.take_key(KeyCode::Enter) {
                Asked::TryAgain(_, to) => Some(to.kind),
                _ => None,
            };
            assert_eq!(asked, kind, "{says}");
        }
    }

    #[test]
    fn the_choice_moves_between_the_first_and_the_last() {
        let mut page = page(picked(), &record(0));
        for (key, chosen) in [
            (KeyCode::Up, 0),
            (KeyCode::Down, 1),
            (KeyCode::Down, 1),
            (KeyCode::Up, 0),
        ] {
            assert_eq!(page.take_key(key), Asked::Nothing);
            assert_eq!(page.chosen, chosen);
        }
    }

    #[test]
    fn a_long_name_is_left_out_of_the_line_of_keys() {
        let mut page = page(picked(), &record(0));
        page.before = "a".repeat(LONGEST_NAME);
        assert_eq!(page.escape(), format!("stay with {}", page.before));
        page.before.push('a');
        assert_eq!(page.escape(), "stay with this model");
    }
}
