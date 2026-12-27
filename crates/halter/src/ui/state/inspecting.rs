//! What /inspect does: an inspection of the work, and the page of the faults that it showed.

use halter_core::event::{Entry, Line};
use halter_core::rewind::untouched_text;
use halter_core::session::InspectionEnd;
use ratatui::crossterm::event::KeyCode;

use super::{Action, Activity, Focus, InspectorModel, Page, ScreenAction, State};
use crate::ui::inspection_page::{Asked, InspectionPage, ended_early};
use crate::ui::item_lines::why_it_ended;

impl State {
    /// Shows the faults of the last inspection, or has the inspector try the work when there are none
    /// of the work as it is now.
    pub(super) fn inspect(&mut self) -> Option<Action> {
        let Some(page) = InspectionPage::of_the_last(&self.lines) else {
            return self.start_inspection();
        };
        self.open_page(Page::Inspection(Box::new(page)));
        None
    }

    /// Has the inspector try the work, or says why it can't.
    fn start_inspection(&mut self) -> Option<Action> {
        if let Some(busy) = self.busy_with() {
            self.note = Some(busy.to_owned());
            return None;
        }
        if self.may_not_be_sent() {
            return None;
        }
        let may_be_anywhere = match &self.inspector {
            Ok(model) => *model == InspectorModel::Another,
            Err(why) => {
                self.notice(why.clone());
                return None;
            }
        };
        // Its place was looked at only if the session began with this setting.
        if may_be_anywhere && self.keeps_to_local == Some(true) {
            let why = "Only models on this machine are allowed now, and the inspector's may be \
                       elsewhere. Open the session again to have Halter look where it runs.";
            self.notice(why.to_owned());
            return None;
        }
        if self.prompt_count() == 0 {
            self.note = Some("There is nothing to inspect before your first prompt.".to_owned());
            return None;
        }
        self.inspecting = Some(0);
        self.activity = Activity::Working;
        self.follow_the_newest();
        Some(Action::Inspect)
    }

    /// Takes in that the inspection is over. The page of its faults opens by itself only where that
    /// takes nothing away that the user is reading or writing.
    pub(super) fn inspection_done(&mut self, end: InspectionEnd) {
        self.inspecting = None;
        self.stop_armed = false;
        self.activity = Activity::Idle;
        let has_a_line = matches!(end, InspectionEnd::Ended { .. });
        match end {
            InspectionEnd::NotStarted { why } => self.notice(why),
            InspectionEnd::Stopped { end } => self.notice(format!(
                "The inspection was over before the inspector tried anything. {}",
                why_it_ended(&end)
            )),
            InspectionEnd::Ended { no_diff, .. } => {
                if let Some(why) = no_diff {
                    self.notice(format!(
                        "The inspector got the names of the changed files and no diff: {}.",
                        untouched_text(&why)
                    ));
                }
            }
        }
        if self.focus == Focus::Out {
            self.ring();
        }
        // The faults of an earlier inspection are not what this one showed.
        let page = has_a_line.then(|| InspectionPage::of_the_last(&self.lines));
        let Some(page) = page.flatten() else {
            return;
        };
        let is_free = self.page.is_none()
            && self.question.is_none()
            && self.scrolled_to.is_none()
            && self.writing.is_empty()
            && self.waiting.is_empty();
        if is_free {
            self.open_page(Page::Inspection(Box::new(page)));
        } else {
            self.note = Some("Type /inspect to see the faults.".to_owned());
        }
    }

    /// Says in the conversation how many faults the inspection of `line` showed. The session's lines
    /// before it are `record`.
    pub(super) fn tell_what_an_inspection_showed(&mut self, record: &[Line], line: &Line) {
        let Entry::Inspected {
            helper, findings, ..
        } = &line.entry
        else {
            return;
        };
        let mut words = match findings.len() {
            0 => "The inspector showed no fault. It misses many, so the work can still be wrong."
                .to_owned(),
            1 => "The inspector showed 1 fault.".to_owned(),
            count => format!("The inspector showed {count} faults."),
        };
        if let Some(early) = ended_early(record, *helper) {
            words.extend([" ", &early]);
        }
        self.notice(words);
    }

    /// Takes a key while the page of the faults is shown.
    pub(super) fn key_in_inspection(&mut self, code: KeyCode) -> Option<Action> {
        let Some(Page::Inspection(page)) = &mut self.page else {
            return None;
        };
        self.note = None;
        match page.take_key(code) {
            Asked::Nothing => {}
            Asked::Close => self.page = None,
            Asked::NoneTicked => {
                self.note = Some("Tick a fault with space first.".to_owned());
            }
            Asked::Read(text) => self.screen_action = Some(ScreenAction::ReadText(text)),
            Asked::Again => {
                self.page = None;
                return self.start_inspection();
            }
            Asked::HandOver(message) => {
                if let Some(busy) = self.busy_with() {
                    self.note = Some(busy.to_owned());
                } else if !self.may_not_be_sent() {
                    self.page = None;
                    return Some(self.send_message(message.clone(), message));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use halter_core::checkpoints::CheckpointFailure;
    use halter_core::event::EndReason;
    use halter_core::profile::Profile;
    use halter_core::receipt::FilesUntouched;
    use halter_core::session::Event;
    use ratatui::crossterm::event::KeyEvent;
    use serde_json::json;

    use super::*;
    use crate::ui::sample::{
        inspection, prompt_ended, prompt_started, session_started, two_faults,
    };
    use crate::ui::settings::Bell;
    use crate::ui::state::Item;

    fn typed(state: &mut State, text: &str) -> Option<Action> {
        for character in text.chars() {
            state.take_key(KeyEvent::from(KeyCode::Char(character)));
        }
        state.take_key(KeyEvent::from(KeyCode::Enter))
    }

    fn at_rest() -> State {
        let mut state = State::new();
        for event in [
            session_started(),
            prompt_started(1, "00:00.000", "fix the failing date test"),
            prompt_ended(2, "00:42.000"),
        ] {
            state.take_event(event);
        }
        state
    }

    fn inspecting() -> State {
        let mut state = at_rest();
        assert_eq!(typed(&mut state, "/inspect"), Some(Action::Inspect));
        assert!(state.runs());
        state
    }

    fn end(state: &mut State, faults: &serde_json::Value, no_diff: Option<FilesUntouched>) {
        for event in inspection(3, "completed", faults) {
            state.take_event(event);
        }
        let end = EndReason::Completed;
        state.take_event(Event::InspectionDone(InspectionEnd::Ended { end, no_diff }));
    }

    fn last_notice(state: &State) -> &str {
        match state.items.last() {
            Some(Item::Notice { text, .. }) => text,
            other => panic!("not a notice: {other:?}"),
        }
    }

    #[test]
    fn the_faults_open_by_themselves_and_the_ticked_ones_start_a_prompt() {
        let mut state = inspecting();
        end(&mut state, &two_faults(), None);
        assert_eq!(state.inspecting, None);
        assert_eq!(last_notice(&state), "The inspector showed 2 faults.");
        assert!(matches!(state.page, Some(Page::Inspection(_))));

        let key = |state: &mut State, code| state.take_key(KeyEvent::from(code));
        assert_eq!(key(&mut state, KeyCode::Enter), None);
        assert!(state.page.is_some() && state.note.is_some());
        key(&mut state, KeyCode::Char(' '));
        let Some(Action::Send(message)) = key(&mut state, KeyCode::Enter) else {
            panic!("the ticked fault goes to the model");
        };
        assert!(message.contains("A leap day is refused in 2028."));
        assert!(!message.contains("week view"));
        assert!(state.page.is_none() && state.runs());
    }

    #[test]
    fn an_inspection_that_never_began_says_so_and_shows_no_earlier_faults() {
        let mut state = inspecting();
        end(&mut state, &two_faults(), None);
        for over in [
            InspectionEnd::Stopped {
                end: EndReason::Cancelled,
            },
            InspectionEnd::NotStarted {
                why: "Nothing was inspected, before the inspector tried anything.".to_owned(),
            },
        ] {
            let again = state.take_key(KeyEvent::from(KeyCode::Char('i')));
            assert_eq!(again, Some(Action::Inspect));
            state.take_event(Event::InspectionDone(over));
            assert!(state.page.is_none() && !state.runs());
            let said = last_notice(&state);
            assert!(
                said.contains("before the inspector tried anything"),
                "{said}"
            );
            typed(&mut state, "/inspect");
        }
    }

    #[test]
    fn the_bell_rings_only_for_a_user_who_looks_elsewhere() {
        for (focus, rings) in [(Focus::Out, true), (Focus::In, false)] {
            let mut state = inspecting();
            state.screen_action = None;
            state.bell = Bell::On;
            state.focus = focus;
            end(&mut state, &json!([]), None);
            let rang = matches!(state.screen_action, Some(ScreenAction::Bell));
            assert_eq!(rang, rings);
        }
    }

    #[test]
    fn each_inspection_in_a_record_is_told_by_its_own_end() {
        let mut state = at_rest();
        let mut record = state.lines.clone();
        let first = record.len() as u64;
        let mut lines = inspection(first, "cancelled", &json!([])).to_vec();
        lines.extend(inspection(first + 3, "completed", &json!([])));
        for (place, event) in lines.into_iter().enumerate() {
            let Event::Recorded(mut line) = event else {
                panic!("an inspection has only lines");
            };
            if place > 2 {
                match &mut line.entry {
                    Entry::HelperStarted { helper, .. }
                    | Entry::HelperEnded { helper, .. }
                    | Entry::Inspected { helper, .. } => *helper = 2,
                    _ => {}
                }
            }
            record.push(line);
        }
        let told = |state: &mut State, place: usize| {
            let line = record[place].clone();
            state.tell_what_an_inspection_showed(&record, &line);
            last_notice(state).to_owned()
        };
        let first = record.len() - 4;
        let cut_short = "Not all of the work was tried.";
        assert!(told(&mut state, first).contains(cut_short));
        assert!(!told(&mut state, first + 3).contains(cut_short));
    }

    #[test]
    fn the_faults_wait_for_a_user_who_is_writing() {
        let mut state = inspecting();
        state.take_key(KeyEvent::from(KeyCode::Char('a')));
        end(&mut state, &two_faults(), None);
        assert!(state.page.is_none());
        let note = state.note.clone().expect("a note says where they are");
        assert!(note.contains("/inspect"), "{note}");

        state.take_key(KeyEvent::from(KeyCode::Backspace));
        assert_eq!(typed(&mut state, "/inspect"), None);
        assert!(matches!(state.page, Some(Page::Inspection(_))));
        let again = state.take_key(KeyEvent::from(KeyCode::Char('i')));
        assert_eq!(again, Some(Action::Inspect));
        assert!(state.page.is_none());
    }

    #[test]
    fn an_inspection_without_a_fault_or_a_diff_says_so() {
        let mut state = inspecting();
        let failure = CheckpointFailure::DiskFull;
        let why = FilesUntouched::StoreFailed { failure };
        end(&mut state, &json!([]), Some(why));
        assert!(state.page.is_none() && !state.runs());
        assert!(last_notice(&state).contains("no diff"));
        let said = format!("{:?}", state.items);
        assert!(said.contains("showed no fault. It misses many"), "{said}");

        let why = "Nothing was inspected.".to_owned();
        state.take_event(Event::InspectionDone(InspectionEnd::NotStarted { why }));
        assert_eq!(last_notice(&state), "Nothing was inspected.");
    }

    #[test]
    fn only_the_very_model_of_the_session_counts_as_its_own() {
        let model = |id: &str| {
            let text = format!(
                "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\nid = \"{id}\"\n\
                 base_url = \"https://models.example/v1\"\n"
            );
            Profile::from_toml(&text).unwrap().model
        };
        let own = model("example-1");
        let of = |id| InspectorModel::of(&model(id), &own);
        assert_eq!(of("example-1"), InspectorModel::Own);
        assert_eq!(of("example-2"), InspectorModel::Another);
    }

    #[test]
    fn nothing_is_inspected_without_a_prompt_or_an_inspector_that_may_be_used() {
        let mut state = State::new();
        state.take_event(session_started());
        assert_eq!(typed(&mut state, "/inspect"), None);
        assert!(state.note.is_some() && !state.runs());

        let mut state = at_rest();
        state.inspector = Err("Its key is nowhere.".to_owned());
        assert_eq!(typed(&mut state, "/inspect"), None);
        assert_eq!(last_notice(&state), "Its key is nowhere.");

        for (model, starts) in [
            (InspectorModel::Own, true),
            (InspectorModel::Another, false),
        ] {
            let mut state = at_rest();
            state.inspector = Ok(model);
            state.keep_to_local_models(true, None);
            let asked = typed(&mut state, "/inspect");
            assert_eq!(asked.is_some(), starts, "{model:?}");
        }

        let mut state = at_rest();
        state.take_event(prompt_started(3, "01:00.000", "more"));
        assert_eq!(typed(&mut state, "/inspect"), None);
        assert_eq!(state.inspecting, None);
    }
}
