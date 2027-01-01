//! What the screen's keys and the session's lines do to its background jobs: the page that lists
//! them, and the question before the session that they belong to closes.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use halter_core::command_result::CommandResult;
use halter_core::event::{Entry, Line};
use halter_core::job_result::job_result;
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;

use super::{Action, Activity, Focus, Page, ReplacedBy, ScreenAction, State};
use crate::ui::closing_page::{self, ClosesFor, ClosingPage};
use crate::ui::jobs_page::{self, JobsPage};
use crate::ui::listed_jobs::{ListedJob, listed_jobs, running_jobs};
use crate::ui::step_lines::ended_job;

/// What the screen keeps because of the background jobs.
#[derive(Debug, Default)]
pub(super) struct BesideJobs {
    pub(super) opening_again: OpeningAgain,
    slept: SleptBesideJobs,
}

/// Whether the session may open again, with what the user turned on, while jobs run that this
/// stops.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum OpeningAgain {
    /// The user is asked first.
    #[default]
    AsksFirst,
    /// They agreed.
    Agreed,
    /// They want the jobs to go on, so it waits until none runs.
    Waits,
}

/// The least time between two looks at the clocks that counts as the machine's sleep. The two are
/// not read at the same moment.
const SHORTEST_SLEEP: Duration = Duration::from_secs(1);

/// How long the machine slept while background jobs ran.
#[derive(Debug, Default)]
struct SleptBesideJobs {
    /// The time at the last look, and how long the machine had been awake by then.
    last_look: Option<(Timestamp, Duration)>,
    /// The sum for each job, by its number.
    by_job: BTreeMap<u32, Duration>,
}

impl State {
    /// Takes in that it is `now` and that the machine was `awake` for so long. Call it often: a
    /// sleep counts for the jobs that run at the first look after it.
    pub(crate) fn note_sleep(&mut self, now: Timestamp, awake: Duration) {
        let Some((then, awake_then)) = self.beside_jobs.slept.last_look.replace((now, awake))
        else {
            return;
        };
        let passed = Duration::try_from(now.duration_since(then)).unwrap_or_default();
        let slept = passed.saturating_sub(awake.saturating_sub(awake_then));
        if slept < SHORTEST_SLEEP {
            return;
        }
        for job in running_jobs(&self.lines) {
            *self.beside_jobs.slept.by_job.entry(job).or_default() += slept;
        }
        if let Some(Page::Jobs(page)) = &mut self.page {
            page.changed(jobs_awake(&self.lines, &self.beside_jobs.slept));
        }
    }

    fn jobs_that_run(&self) -> Vec<ListedJob> {
        let mut jobs = listed_jobs(&self.lines);
        jobs.retain(|job| job.end.is_none());
        jobs
    }

    /// Shows the page of background jobs.
    pub(super) fn open_jobs(&mut self) {
        let page = JobsPage::new(jobs_awake(&self.lines, &self.beside_jobs.slept));
        self.open_page(Page::Jobs(Box::new(page)));
    }

    /// Reads what the page of jobs shows of the session's `outputs` folder and of the project in
    /// `workspace`, once it is old at `now`. Returns whether the screen changed.
    pub(crate) fn look_at_jobs(
        &mut self,
        outputs: &Path,
        workspace: &Path,
        now: Timestamp,
    ) -> bool {
        match &mut self.page {
            Some(Page::Jobs(page)) => page.look(outputs, workspace, now),
            _ => false,
        }
    }

    /// Takes in the newest line of the record, when it is about a job. The bell rings for a job that
    /// ends by itself while no prompt runs and the user is in another window: the model hears of it
    /// only with their next message.
    pub(super) fn job_recorded(&mut self) {
        let Some(entry) = self.lines.last().map(|line| &line.entry) else {
            return;
        };
        let rings = match entry {
            Entry::JobStarted { .. } => false,
            Entry::JobEnded { ending, .. } => ending.is_by_itself(),
            _ => return,
        };
        if rings && self.activity == Activity::Idle && self.focus == Focus::Out {
            self.screen_action = Some(ScreenAction::Bell);
        }
        let running = self.jobs_that_run();
        match &mut self.page {
            Some(Page::Jobs(page)) => {
                page.changed(jobs_awake(&self.lines, &self.beside_jobs.slept));
            }
            Some(Page::Closing(page)) => page.changed(running),
            _ => {}
        }
    }

    /// Takes a key while the page of jobs is shown.
    pub(super) fn key_in_jobs(&mut self, code: KeyCode) -> Option<Action> {
        let Some(Page::Jobs(page)) = &mut self.page else {
            return None;
        };
        match page.take_key(code) {
            jobs_page::Asked::Nothing => {}
            jobs_page::Asked::Close => self.page = None,
            jobs_page::Asked::Turn => self.page_top = 0,
            jobs_page::Asked::Up(rows) => self.page_top = self.page_top.saturating_sub(rows),
            jobs_page::Asked::Down(rows) => self.page_top += rows,
            jobs_page::Asked::Stop(job) => return Some(Action::StopJob(job)),
        }
        None
    }

    /// Asks whether the session may close for `closes_for`, when a job runs that this stops. Returns
    /// whether the user is asked. A session that already gives way to another stops its jobs anyway.
    pub(super) fn asks_before_it_stops_jobs(&mut self, closes_for: ClosesFor) -> bool {
        let running = self.jobs_that_run();
        if running.is_empty() || self.replaced_by.is_some() {
            return false;
        }
        let page = ClosingPage::new(running, closes_for);
        self.open_page(Page::Closing(Box::new(page)));
        true
    }

    /// Whether the session can open again now as far as its jobs go. The user is asked when one
    /// runs, but not in the middle of a text.
    pub(super) fn jobs_let_it_open_again(&mut self) -> bool {
        if self.jobs_running == 0 {
            self.beside_jobs.opening_again = OpeningAgain::AsksFirst;
            return true;
        }
        match self.beside_jobs.opening_again {
            OpeningAgain::Agreed => {
                self.beside_jobs.opening_again = OpeningAgain::AsksFirst;
                true
            }
            OpeningAgain::AsksFirst if self.writing.is_empty() => {
                !self.asks_before_it_stops_jobs(ClosesFor::OpeningAgain)
            }
            OpeningAgain::AsksFirst | OpeningAgain::Waits => false,
        }
    }

    /// Takes a key while the question before the session closes is shown.
    pub(super) fn key_in_closing(&mut self, code: KeyCode) -> Option<Action> {
        let Some(Page::Closing(page)) = &self.page else {
            return None;
        };
        let asked = page.take_key(code);
        let closes_for = page.closes_for().clone();
        match asked {
            closing_page::Asked::Nothing => None,
            closing_page::Asked::Stay => {
                self.page = None;
                if closes_for == ClosesFor::OpeningAgain {
                    self.beside_jobs.opening_again = OpeningAgain::Waits;
                    self.note = Some("What you changed waits until no job runs.".to_owned());
                }
                None
            }
            closing_page::Asked::Close(closes_for) => {
                self.page = None;
                self.close_for(closes_for)
            }
        }
    }

    /// Closes the session, whose jobs may be stopped.
    fn close_for(&mut self, closes_for: ClosesFor) -> Option<Action> {
        match closes_for {
            ClosesFor::Leaving => Some(self.leave()),
            ClosesFor::NewSession => {
                self.wait_for(ReplacedBy::NewSession);
                Some(Action::NewSession)
            }
            ClosesFor::EarlierSession(id) => {
                self.wait_for(ReplacedBy::EarlierSession);
                Some(Action::OpenSession(id))
            }
            ClosesFor::OpeningAgain => {
                self.beside_jobs.opening_again = OpeningAgain::Agreed;
                None
            }
        }
    }

    /// Leaves Halter, or asks first when jobs run.
    pub(super) fn quit(&mut self) -> Option<Action> {
        if self.asks_before_it_stops_jobs(ClosesFor::Leaving) {
            return None;
        }
        Some(self.leave())
    }

    fn leave(&mut self) -> Action {
        self.session_ends();
        Action::Quit
    }

    /// Asks for the earlier session that the user picked, in this one's place.
    pub(crate) fn open_session(&mut self, session_id: String) -> Option<Action> {
        if self.asks_before_it_stops_jobs(ClosesFor::EarlierSession(session_id.clone())) {
            return None;
        }
        self.close_for(ClosesFor::EarlierSession(session_id))
    }
}

/// How the command of a background job went, when `line` says that it ended with an exit code. That is
/// a result about the job with this `output`, and the lines before it are in `record`.
pub(super) fn result_of_a_job(record: &[Line], line: &Line, output: &str) -> Option<CommandResult> {
    let (number, exit_code) = ended_job(output)?;
    let before = record.iter().take_while(|earlier| earlier.seq < line.seq);
    job_result(before.chain([line]), number, exit_code)
}

/// The jobs of `lines`, where the start of each that runs is later by the time that was `slept`.
fn jobs_awake(lines: &[Line], slept: &SleptBesideJobs) -> Vec<ListedJob> {
    let mut jobs = listed_jobs(lines);
    for job in jobs.iter_mut().filter(|job| job.end.is_none()) {
        let slept = slept.by_job.get(&job.number).copied().unwrap_or_default();
        job.started = job.started.checked_add(slept).unwrap_or(job.started);
    }
    jobs
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use halter_core::job_ending::JobEnding;
    use halter_core::session::Event;
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
    use serde_json::json;

    use super::*;
    use crate::additions::Addition;
    use crate::model_choices::tests::made_up_choices;
    use crate::model_choices::{Picked, PickedFor};
    use crate::ui::sample::{
        job_ended, job_exit, job_started, prompt_ended, prompt_started, session_started,
        turn_started,
    };

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::from(code)
    }

    /// A moment in the hour of the sample's lines.
    fn at(time: &str) -> Timestamp {
        format!("2027-01-10T09:{time}Z").parse().unwrap()
    }

    fn control(letter: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL)
    }

    fn typed(state: &mut State, text: &str) {
        for character in text.chars() {
            state.take_key(key(KeyCode::Char(character)));
        }
    }

    fn run(state: &mut State, command: &str) -> Option<Action> {
        typed(state, command);
        state.take_key(key(KeyCode::Enter))
    }

    /// A job ending with exit code 0.
    fn done(seq: u64, job: u32) -> Event {
        let ending = job_exit(0);
        job_ended(seq, "01:00.000", job, &ending, 1000, 10)
    }

    /// A session at rest with two jobs that run.
    fn with_two_jobs() -> State {
        let mut state = State::new();
        for event in [
            session_started(),
            prompt_started(1, "00:00.000", "start the server"),
            turn_started(2, "00:00.010"),
            job_started(3, "00:01.000", 1, "npm run dev", &[5173]),
            job_started(4, "00:02.000", 2, "make watch", &[]),
            prompt_ended(5, "00:42.000"),
        ] {
            state.take_event(event);
        }
        state
    }

    fn asks(state: &State) -> bool {
        matches!(state.page, Some(Page::Closing(_)))
    }

    #[test]
    fn leaving_asks_once_while_jobs_run() {
        for (case, leaves) in [("typed", None), ("d", Some('d')), ("c", Some('c'))] {
            let mut state = with_two_jobs();
            let leave = |state: &mut State| match leaves {
                None => run(state, "/quit"),
                Some('c') => state
                    .take_key(control('c'))
                    .or_else(|| state.take_key(control('c'))),
                Some(letter) => state.take_key(control(letter)),
            };
            assert_eq!(leave(&mut state), None, "{case}");
            assert!(asks(&state), "{case}");
            assert!(state.keeps_comments_out().is_some(), "{case}");
            assert_eq!(state.take_key(key(KeyCode::Esc)), None);
            assert!(state.page.is_none() && !state.leaving, "{case}");
            assert_eq!(state.keeps_comments_out(), None, "{case}");

            leave(&mut state);
            let yes = leaves.map_or(key(KeyCode::Char('y')), control);
            assert_eq!(state.take_key(yes), Some(Action::Quit), "{case}");
            assert!(state.leaving, "{case}");
        }

        let mut state = with_two_jobs();
        state.take_event(done(6, 1));
        state.take_event(done(7, 2));
        assert_eq!(run(&mut state, "/quit"), Some(Action::Quit));
    }

    #[test]
    fn a_control_key_that_does_not_leave_says_no_yes() {
        let mut state = with_two_jobs();
        run(&mut state, "/quit");
        assert_eq!(state.take_key(control('y')), None);
        assert!(!state.leaving);
    }

    #[test]
    fn another_session_takes_this_ones_place_only_after_a_yes() {
        let mut state = with_two_jobs();
        assert_eq!(run(&mut state, "/new"), None);
        assert!(asks(&state));
        let yes = state.take_key(key(KeyCode::Char('y')));
        assert_eq!(yes, Some(Action::NewSession));
        assert_eq!(state.replaced_by, Some(ReplacedBy::NewSession));

        let mut state = with_two_jobs();
        assert_eq!(state.open_session("0193f2a1".to_owned()), None);
        assert_eq!(state.replaced_by, None);
        let yes = state.take_key(key(KeyCode::Char('y')));
        assert_eq!(yes, Some(Action::OpenSession("0193f2a1".to_owned())));
        assert_eq!(state.replaced_by, Some(ReplacedBy::EarlierSession));
        // The jobs stop with it already, so leaving asks nothing more.
        assert_eq!(run(&mut state, "/quit"), Some(Action::Quit));
    }

    fn server() -> Addition {
        Addition::Server("docs".to_owned())
    }

    #[test]
    fn what_the_user_turned_on_waits_for_their_yes_or_for_the_jobs() {
        let gives = Some(Action::GiveMore(BTreeSet::from([server()])));

        let mut state = with_two_jobs();
        state.join(server(), true);
        typed(&mut state, "ye");
        assert_eq!(state.due(), None);
        assert!(state.page.is_none(), "a text is being written");
        state.clear_writing();
        assert_eq!(state.due(), None);
        assert!(asks(&state));
        assert_eq!(state.take_key(key(KeyCode::Char('y'))), None);
        assert_eq!(state.due(), gives);

        let mut state = with_two_jobs();
        state.join(server(), true);
        state.due();
        state.take_key(key(KeyCode::Char('n')));
        assert_eq!(
            state.note.as_deref(),
            Some("What you changed waits until no job runs.")
        );
        state.take_event(done(6, 1));
        assert_eq!(state.due(), None);
        assert!(state.page.is_none(), "it was asked once");
        state.join(Addition::Server("tracker".to_owned()), true);
        state.due();
        assert!(asks(&state), "another change asks again");
        state.take_key(key(KeyCode::Char('n')));
        state.join(Addition::Server("tracker".to_owned()), false);
        state.take_event(done(7, 2));
        assert_eq!(state.due(), gives);
    }

    #[test]
    fn a_picked_model_takes_over_though_something_else_waits_for_the_jobs() {
        let mut state = with_two_jobs();
        state.join(server(), true);
        state.due();
        let picked = Box::new(Picked {
            profile: made_up_choices().used[0].profile.clone(),
            agreed: None,
            counts: PickedFor::ThisSession,
            prices: None,
            window_tokens: None,
            speed: None,
        });
        state.picked = Some(picked.clone());
        assert_eq!(state.due(), None, "the question is on the screen");
        state.take_key(key(KeyCode::Char('n')));
        assert_eq!(state.due(), Some(Action::ChangeModel(picked)));
    }

    #[test]
    fn a_new_key_that_waits_for_the_jobs_holds_no_message_back() {
        let mut state = with_two_jobs();
        state.has_new_key = true;
        assert_eq!(state.due(), None);
        state.take_key(key(KeyCode::Esc));
        assert_eq!(
            run(&mut state, "go on"),
            Some(Action::Send("go on".to_owned()))
        );
        state.take_event(prompt_started(6, "00:50.000", "go on"));
        state.take_event(done(7, 1));
        state.take_event(done(8, 2));
        assert_eq!(state.due(), None, "a prompt runs");
        state.take_event(prompt_ended(9, "01:10.000"));
        assert_eq!(state.due(), Some(Action::UseNewKey));
        assert_eq!(state.due(), None);
    }

    #[test]
    fn the_question_takes_no_key_before_it_has_been_in_sight_a_moment() {
        let mut state = with_two_jobs();
        run(&mut state, "/quit");
        let y = key(KeyCode::Char('y'));
        assert_eq!(state.take_key_at(y, at("01:00")), None);
        if let Some(Page::Closing(page)) = &mut state.page {
            page.drawn_at(at("01:00"));
            page.drawn_at(at("01:01"));
        }
        assert_eq!(state.take_key_at(y, at("01:00.4")), None);
        assert_eq!(state.take_key_at(y, at("01:00.5")), Some(Action::Quit));

        // The key that opened the question is held down.
        let mut state = with_two_jobs();
        assert_eq!(state.take_key(control('d')), None);
        let drawn = |state: &mut State, time: &str| {
            if let Some(Page::Closing(page)) = &mut state.page {
                page.drawn_at(at(time));
            }
        };
        for (shown, pressed) in [("02:00", "02:00.6"), ("02:00.7", "02:01.6")] {
            drawn(&mut state, shown);
            assert_eq!(state.take_key_at(control('d'), at(pressed)), None);
        }
        drawn(&mut state, "02:02");
        let quits = state.take_key_at(control('d'), at("02:03"));
        assert_eq!(quits, Some(Action::Quit));
    }

    #[test]
    fn the_time_of_a_job_leaves_out_the_machines_sleep() {
        let mut state = with_two_jobs();
        let looks = |state: &mut State, time: &str, awake: u64| {
            state.note_sleep(at(time), Duration::from_secs(awake));
        };
        looks(&mut state, "01:00", 500);
        looks(&mut state, "02:00", 560);
        looks(&mut state, "32:00", 560);
        state.take_event(job_started(6, "33:00.000", 3, "make docs", &[]));
        run(&mut state, "/jobs");
        let started = |state: &State| {
            let Some(Page::Jobs(page)) = &state.page else {
                panic!("the page of jobs is open");
            };
            page.started()
        };
        assert_eq!(started(&state), [at("30:01"), at("30:02"), at("33:00")]);

        // The clocks are never read at the very same moment, and one can be set back.
        looks(&mut state, "33:00.9", 620);
        looks(&mut state, "20:00", 620);
        assert_eq!(started(&state), [at("30:01"), at("30:02"), at("33:00")]);
        looks(&mut state, "40:00", 640);
        assert_eq!(started(&state), [at("49:41"), at("49:42"), at("52:40")]);

        state.take_event(done(7, 1));
        assert_eq!(
            started(&state)[0],
            at("00:01"),
            "its end says how long it ran"
        );
    }

    #[test]
    fn a_job_that_ends_by_itself_after_the_prompt_rings_for_a_user_elsewhere() {
        let by_model = JobEnding::StoppedByModel;
        for (case, focus, by_itself, prompt, rings) in [
            ("away", Focus::Out, true, false, true),
            ("here", Focus::In, true, false, false),
            ("stopped", Focus::Out, false, false, false),
            ("a prompt runs", Focus::Out, true, true, false),
        ] {
            let mut state = with_two_jobs();
            state.focus = focus;
            if prompt {
                state.take_event(prompt_started(6, "00:50.000", "go on"));
                state.take_event(turn_started(7, "00:50.010"));
            }
            state.take_event(if by_itself {
                done(8, 1)
            } else {
                job_ended(8, "01:00.000", 1, &by_model, 1000, 10)
            });
            let rang = state.screen_action == Some(ScreenAction::Bell);
            assert_eq!(rang, rings, "{case}");
        }
    }

    #[test]
    fn the_open_list_takes_in_jobs_that_start_and_end() {
        let mut state = with_two_jobs();
        run(&mut state, "/jobs");
        state.take_event(done(6, 1));
        let stop = key(KeyCode::Char('s'));
        assert_eq!(state.take_key(stop), None, "the first job has ended");
        state.take_event(job_started(7, "00:50.000", 3, "make docs", &[]));
        for _ in 0..2 {
            state.take_key(key(KeyCode::Down));
        }
        assert_eq!(state.take_key(stop), Some(Action::StopJob(3)));
    }

    #[test]
    fn a_jobs_output_scrolls_with_the_keys_from_its_top() {
        let mut state = with_two_jobs();
        run(&mut state, "/jobs");
        state.page_top = 7;
        state.take_key(key(KeyCode::Enter));
        let mut tops = vec![state.page_top];
        for code in [KeyCode::Down, KeyCode::Down, KeyCode::Down, KeyCode::Up] {
            state.take_key(key(code));
            tops.push(state.page_top);
        }
        assert_eq!(tops, [0, 1, 2, 3, 2]);
    }

    #[test]
    fn a_job_is_stopped_from_the_list_and_from_its_output() {
        let mut state = with_two_jobs();
        assert_eq!(run(&mut state, "/jobs"), None);
        let s = key(KeyCode::Char('s'));
        assert_eq!(state.take_key(s), Some(Action::StopJob(1)));
        assert_eq!(state.take_key(s), None, "it is being stopped already");
        state.take_key(key(KeyCode::Down));
        state.take_key(key(KeyCode::Enter));
        assert_eq!(state.take_key(s), Some(Action::StopJob(2)));
        state.take_key(key(KeyCode::Esc));
        assert!(matches!(state.page, Some(Page::Jobs(_))));
        state.take_key(key(KeyCode::Esc));
        assert!(state.page.is_none());
    }

    #[test]
    fn a_job_call_names_what_it_does_in_the_conversation() {
        use crate::ui::sample::line;
        use crate::ui::state::Item;

        let mut state = with_two_jobs();
        state.take_event(prompt_started(6, "00:50.000", "stop it"));
        state.take_event(line(
            7,
            "00:51.000",
            "tool_call_started",
            json!({"call_id": "c7", "name": "job", "input": {"action": "stop", "job": 2}}),
        ));
        assert!(matches!(
            state.items.last(),
            Some(Item::Command { command, .. }) if command == "Stop job 2"
        ));
    }

    #[test]
    fn a_wait_shows_how_the_command_of_the_job_went() {
        use crate::ui::sample::{call_finished, own_call_started, reply_with_calls};
        use crate::ui::state::Item;
        for (command, output, words) in [
            (
                "pytest | tail",
                "1 failed in 0.1s",
                "✗ job: 1 failed, exit code 0",
            ),
            ("pytest | tail", "1 passed in 0.1s", "job: 1 passed"),
            ("make | tail", "", "job result not known"),
            ("make", "", "job finished"),
            // What an earlier wait showed is not in the output of the last one.
            (
                "go test ./... | tee log",
                "ok  \tshop/web\t0.010s",
                "✗ job: test run failed, 1 package passed, exit code 0",
            ),
        ] {
            let mut state = State::new();
            state.take_event(session_started());
            let input = json!({"action": "wait", "job": 1});
            state.take_event(prompt_started(1, "00:01.000", "test it"));
            state.take_event(job_started(2, "00:02.000", 1, command, &[]));
            let mut waits = vec![format!(
                "Job 1 ({command}) ended after 7s with exit code 0.\n{output}"
            )];
            if command.starts_with("go") {
                let failed = "Job 1 ({}) is running, 3s so far.\nFAIL\tshop/dates\t0.010s";
                waits.insert(0, failed.replace("{}", command));
            }
            let at = "00:09.000";
            for (first, output) in (3..).step_by(3).zip(waits) {
                let calls = [("c1", "job", input.clone())];
                state.take_event(reply_with_calls(first, at, "", &calls));
                state.take_event(own_call_started(first + 1, at, "c1", ("job", &input)));
                let ended = call_finished(first + 2, at, "c1", "completed", &output, None, None);
                state.take_event(ended);
            }

            let mut again = State::new();
            again.show_earlier(&state.lines);
            for state in [&state, &again] {
                let Some(Item::Command {
                    mark,
                    command,
                    end: Some(end),
                    ..
                }) = state.items.last()
                else {
                    panic!("the wait is a step: {:?}", state.items);
                };
                let theme = &crate::ui::theme::DARK;
                let shown = crate::ui::step_lines::job_result(command, mark, end, theme).unwrap();
                assert_eq!(format!("{} {}", shown.0, shown.1).trim_start(), words);
            }
        }
    }

    #[test]
    fn only_a_finished_call_about_a_job_that_ended_tells_how_its_command_went() {
        use crate::ui::sample::{call_finished, own_call_started, reply_with_calls};
        use crate::ui::state::Item;
        let ended = "Job 1 (make) ended after 7s with exit code 0.";
        let runs = "Job 1 (make) is running, 7s so far.";
        for (tool, status, output, tells) in [
            ("job", "completed", ended, true),
            ("job", "completed", runs, false),
            ("job", "failed", ended, false),
            ("web_search", "completed", ended, false),
        ] {
            let mut state = with_two_jobs();
            let input = json!({"action": "wait", "job": 1, "query": "make"});
            let at = "00:50.000";
            for event in [
                job_started(6, at, 1, "make", &[]),
                prompt_started(7, at, "wait for it"),
                reply_with_calls(8, at, "", &[("c1", tool, input.clone())]),
                own_call_started(9, at, "c1", (tool, &input)),
                call_finished(10, at, "c1", status, output, None, None),
            ] {
                state.take_event(event);
            }
            let Some(Item::Command { end: Some(end), .. }) = state.items.last() else {
                panic!("the call is a step: {:?}", state.items);
            };
            assert_eq!(end.result.is_some(), tells, "{tool} {status}: {output}");
        }
    }
}
