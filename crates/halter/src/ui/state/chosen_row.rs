//! Choosing a row of the conversation with the keys, to open it or to copy what it ran.

use std::ops::ControlFlow;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Action, Item, ScreenAction, State};
use crate::ui::item_lines::copied_from;
use crate::ui::layout::Heading;
use crate::ui::theme::marks;

/// Which of the rows above and below the chosen one is chosen next.
#[derive(Debug, Clone, Copy)]
enum Next {
    /// The one above it.
    Above,
    /// The one below it.
    Below,
}

impl State {
    /// The row that the keys open and copy from now, or none while they go to the writing area. When
    /// the one chosen is closed away or gone, it is the row that stands in its place.
    pub(crate) fn chosen_row(&self) -> Option<Heading> {
        let is_hidden = self.question.is_some() || self.cut_off.is_some() || self.page.is_some();
        let chosen = self.chosen_row.filter(|_| !is_hidden)?;
        self.items.heading_in_place_of(chosen)
    }

    /// Lets the keys go to the conversation, with the newest row in sight that opens chosen.
    pub(super) fn choose_a_row(&mut self) -> Option<Action> {
        let end = self.top_line() + self.last_view.rows;
        let in_sight = |heading: &Heading| self.items.row_of(*heading).is_some_and(|row| row < end);
        let newest = self.items.headings().rfind(in_sight);
        match newest.or_else(|| self.items.headings().next()) {
            Some(heading) => self.choose(heading),
            None => self.note = Some("There is nothing to open yet.".to_owned()),
        }
        None
    }

    /// Takes a key while a row is chosen, and breaks with what it asks for. A key for the writing area or
    /// for the whole screen is to go on there.
    pub(super) fn key_at_a_row(&mut self, key: KeyEvent) -> ControlFlow<Option<Action>> {
        let Some(chosen) = self.chosen_row() else {
            return ControlFlow::Continue(());
        };
        let alone = key.modifiers.difference(KeyModifiers::SHIFT).is_empty();
        match key.code {
            KeyCode::Up | KeyCode::Tab => self.choose_next(chosen, Next::Above),
            KeyCode::Down => self.choose_next(chosen, Next::Below),
            // The row can have left the window since it was chosen.
            KeyCode::Enter => {
                self.choose(chosen);
                self.turn(chosen);
            }
            KeyCode::Char('c') if alone => {
                self.choose(chosen);
                self.copy_from(chosen);
            }
            KeyCode::Esc => {
                self.chosen_row = None;
                // While Halter works, this is the first of the two presses that stop it, too.
                return ControlFlow::Break(self.escape(false));
            }
            // They scroll, or are for the whole screen.
            KeyCode::PageUp | KeyCode::PageDown | KeyCode::End => {
                return ControlFlow::Continue(());
            }
            KeyCode::Char('c' | 'd' | 'l' | 'o' | 's' | 't' | 'y')
                if key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                return ControlFlow::Continue(());
            }
            _ => {
                self.chosen_row = None;
                return ControlFlow::Continue(());
            }
        }
        ControlFlow::Break(None)
    }

    /// Chooses the row above or below `chosen`, if there is one.
    fn choose_next(&mut self, chosen: Heading, next: Next) {
        let heading = match next {
            Next::Above => {
                let mut headings = self.items.headings().rev();
                headings.find(|heading| *heading == chosen);
                headings.next()
            }
            Next::Below => {
                let mut headings = self.items.headings();
                headings.find(|heading| *heading == chosen);
                headings.next()
            }
        };
        if let Some(heading) = heading {
            self.choose(heading);
        }
    }

    /// Chooses `heading` and brings it into sight.
    fn choose(&mut self, heading: Heading) {
        self.chosen_row = Some(heading);
        let Some(row) = self.items.row_of(heading) else {
            return;
        };
        let (top, rows) = (self.top_line(), self.last_view.rows);
        if row < top {
            self.scroll_to(row);
        } else if row >= top + rows {
            self.scroll_to((row + 1).saturating_sub(rows));
        }
    }

    /// Sends what the step at `heading` ran to the clipboard, or all the commands under a row that stands
    /// over several.
    fn copy_from(&mut self, heading: Heading) {
        let is_one = matches!(heading, Heading::Step(_));
        let copied: Vec<_> = self.items[self.items.under(heading)]
            .iter()
            .filter(|item| is_one || ran_a_command(item))
            .filter_map(copied_from)
            .collect();
        let what = match copied.as_slice() {
            [] => {
                self.note = Some("There is no command here to copy.".to_owned());
                return;
            }
            [(_, what)] => (*what).to_owned(),
            several => format!("{} commands", several.len()),
        };
        let texts: Vec<_> = copied.into_iter().map(|(text, _)| text).collect();
        self.note = Some(format!("Sent {what} to the clipboard."));
        self.screen_action = Some(ScreenAction::Copy(texts.join("\n")));
    }
}

/// Whether `item` is a shell command, which can be run again from a copy of it.
fn ran_a_command(item: &Item) -> bool {
    matches!(item, Item::Command { mark, .. } if *mark == marks::COMMAND)
}

#[cfg(test)]
mod tests {
    use halter_core::session::Event;
    use jiff::Timestamp;
    use serde_json::json;

    use super::super::Page;
    use super::*;
    use crate::ui::item_lines::ItemLook;
    use crate::ui::layout::{Detail, Layout, Spacing, View};
    use crate::ui::sample::{
        call_finished, command_started, edit_started, line, prompt_ended, prompt_started, reply,
        session_started, turn_started,
    };
    use crate::ui::theme::DARK;

    fn press(state: &mut State, code: KeyCode) -> Option<Action> {
        state.take_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    /// Lays out the conversation as a window of `rows` rows shows it.
    fn draw(state: &mut State, rows: usize) {
        let look = ItemLook {
            width: 80,
            layout: Layout {
                view: state.view,
                spacing: Spacing::Compact,
                picture_hint: None,
                page_key: None,
            },
            theme: DARK,
        };
        let now: Timestamp = "2027-01-10T09:30:00Z".parse().unwrap();
        state.conversation_in_sight(rows, now, &look);
    }

    fn ran(seq: u64, command: &str) -> [Event; 2] {
        let id = format!("call-{seq}");
        [
            command_started(seq, "00:01.000", &id, command),
            call_finished(
                seq + 1,
                "00:02.000",
                &id,
                "completed",
                "exit code 0\n",
                Some(0),
                Some(9),
            ),
        ]
    }

    fn an_edit(seq: u64) -> Event {
        let input = json!({"path": "dates.py", "old_text": "31", "new_text": "30"});
        edit_started(seq, "00:03.000", "e", &input, (Some("a"), "b"))
    }

    /// A session with work in two parts: a build and a test, and an edit and a test after them.
    fn at_work() -> State {
        let mut state = State::new();
        let mut events = vec![
            session_started(),
            prompt_started(1, "00:00.000", "mend the dates"),
            turn_started(2, "00:00.100"),
        ];
        events.extend(ran(3, "make dates"));
        events.extend(ran(5, "pytest\n"));
        events.push(an_edit(7));
        events.push(call_finished(
            8,
            "00:03.000",
            "e",
            "completed",
            "edited",
            None,
            Some(3),
        ));
        events.extend(ran(9, "pytest"));
        for event in events {
            state.take_event(event);
        }
        draw(&mut state, 20);
        state
    }

    /// Where the titles and steps of `at_work` are among the items, which begin with the prompt.
    const FIRST: Heading = Heading::Part(1);
    const SECOND: Heading = Heading::Part(3);

    #[test]
    fn tab_goes_to_the_newest_row_and_the_arrows_walk_from_there() {
        let mut state = at_work();
        assert_eq!(state.chosen_row(), None);
        press(&mut state, KeyCode::Tab);
        assert_eq!(state.chosen_row(), Some(SECOND));

        for (key, chosen) in [
            (KeyCode::Down, SECOND),
            (KeyCode::Up, FIRST),
            (KeyCode::Up, FIRST),
            (KeyCode::Down, SECOND),
            (KeyCode::Tab, FIRST),
        ] {
            assert_eq!(press(&mut state, key), None);
            assert_eq!(state.chosen_row(), Some(chosen), "{key:?}");
        }
    }

    #[test]
    fn return_opens_the_chosen_row_and_its_steps_can_be_walked_then() {
        let mut state = at_work();
        press(&mut state, KeyCode::Tab);
        press(&mut state, KeyCode::Enter);
        assert_eq!(state.items.detail_of(SECOND, View::Summary), Detail::Open);
        draw(&mut state, 20);

        press(&mut state, KeyCode::Down);
        assert_eq!(state.chosen_row(), Some(Heading::Step(3)));
        press(&mut state, KeyCode::Enter);
        let step = Heading::Step(3);
        assert_eq!(state.items.detail_of(step, View::Summary), Detail::Open);

        // Closed from above, the title stands for the step that is closed away in it.
        state.turn(SECOND);
        draw(&mut state, 20);
        assert_eq!(state.chosen_row(), Some(SECOND));
        press(&mut state, KeyCode::Up);
        assert_eq!(state.chosen_row(), Some(FIRST));
    }

    #[test]
    fn a_letter_goes_back_to_typing_and_is_typed() {
        let mut state = at_work();
        for (key, text) in [
            (KeyCode::Char('x'), "x"),
            (KeyCode::Char('C'), "xC"),
            (KeyCode::Backspace, "x"),
            (KeyCode::Char('o'), "xo"),
        ] {
            press(&mut state, KeyCode::Tab);
            assert!(state.chosen_row().is_some());
            press(&mut state, key);
            assert_eq!(state.chosen_row(), None, "{key:?}");
            assert_eq!(state.text(), text);
        }

        press(&mut state, KeyCode::Tab);
        state.take_paste("yz");
        assert_eq!((state.chosen_row(), state.text().as_str()), (None, "xoyz"));
    }

    #[test]
    fn a_control_key_that_writes_goes_back_to_typing() {
        for letter in ['g', 'h', 'j', 'k', 'v', 'w'] {
            let mut state = at_work();
            press(&mut state, KeyCode::Char('x'));
            press(&mut state, KeyCode::Tab);
            assert!(state.chosen_row().is_some());
            state.take_key(KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL));
            assert_eq!(state.chosen_row(), None, "{letter}");
        }
    }

    #[test]
    fn a_row_that_left_the_window_comes_back_when_it_is_opened_or_copied() {
        for (key, step) in [(KeyCode::Enter, 1), (KeyCode::Char('c'), 4)] {
            let mut state = at_work();
            state.change_view(View::Steps);
            draw(&mut state, 3);
            let chosen = Heading::Step(step);
            state.choose(chosen);
            state.scroll_to(if step == 1 { 4 } else { 0 });
            draw(&mut state, 3);
            press(&mut state, key);
            draw(&mut state, 3);
            let row = state.items.row_of(chosen).unwrap();
            let top = state.top_line();
            assert!((top..top + 3).contains(&row), "{key:?}: {row} from {top}");
            assert_eq!(state.chosen_row(), Some(chosen));
        }
    }

    #[test]
    fn a_rewind_leaves_no_row_chosen() {
        let mut state = at_work();
        state.take_event(prompt_ended(11, "00:09.000"));
        state.take_event(prompt_started(12, "00:10.000", "and the months"));
        draw(&mut state, 20);
        press(&mut state, KeyCode::Tab);
        assert!(state.chosen_row().is_some());
        state.go_back_to(11, &state.lines.clone()[..12]);
        draw(&mut state, 20);
        assert_eq!(state.chosen_row(), None);
    }

    #[test]
    fn esc_goes_back_to_typing_and_counts_as_the_first_of_the_two_that_stop_the_work() {
        let mut state = at_work();
        press(&mut state, KeyCode::Tab);
        assert_eq!(press(&mut state, KeyCode::Esc), None);
        assert_eq!(state.chosen_row(), None);
        assert_eq!(press(&mut state, KeyCode::Esc), Some(Action::Cancel));

        let mut over = at_work();
        over.take_event(prompt_ended(11, "00:09.000"));
        draw(&mut over, 20);
        press(&mut over, KeyCode::Tab);
        assert_eq!(press(&mut over, KeyCode::Esc), None);
        assert_eq!(over.chosen_row(), None);
        assert!(!over.stop_armed && !over.rewind_armed);
    }

    #[test]
    fn c_copies_the_exact_command_of_a_step_and_every_command_of_a_part() {
        let mut state = at_work();
        state.change_view(View::Steps);
        draw(&mut state, 20);
        for (chosen, copied, note) in [
            (
                FIRST,
                "make dates\npytest\n",
                "Sent 2 commands to the clipboard.",
            ),
            (SECOND, "pytest", "Sent the command to the clipboard."),
            (
                Heading::Step(2),
                "pytest\n",
                "Sent the command to the clipboard.",
            ),
            (
                Heading::Step(3),
                "dates.py",
                "Sent the path to the clipboard.",
            ),
        ] {
            state.choose(chosen);
            assert_eq!(press(&mut state, KeyCode::Char('c')), None);
            let asked = state.screen_action.take();
            assert_eq!(asked, Some(ScreenAction::Copy(copied.to_owned())));
            assert_eq!(state.note.as_deref(), Some(note));
            assert_eq!(state.chosen_row(), Some(chosen));
        }
    }

    #[test]
    fn shift_and_tab_switch_the_mode_and_leave_the_row_chosen() {
        let mut state = at_work();
        press(&mut state, KeyCode::Tab);
        press(&mut state, KeyCode::Up);
        state.take_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        assert_eq!(state.screen_action, Some(ScreenAction::SwitchMode));
        assert_eq!(state.chosen_row(), Some(FIRST));
    }

    #[test]
    fn control_c_stops_the_work_and_copies_nothing() {
        let mut state = at_work();
        press(&mut state, KeyCode::Tab);
        let control_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(state.take_key(control_c), Some(Action::Cancel));
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn a_row_that_commands_share_is_walked_opened_and_copied_like_a_title() {
        let mut state = at_work();
        for event in [ran(11, "cat a.py"), ran(13, "rg leap")].concat() {
            state.take_event(event);
        }
        state.change_view(View::Steps);
        draw(&mut state, 20);
        let shared = Heading::Reads(5);
        press(&mut state, KeyCode::Tab);
        assert_eq!(state.chosen_row(), Some(shared));

        press(&mut state, KeyCode::Char('c'));
        let copied = ScreenAction::Copy("cat a.py\nrg leap".to_owned());
        assert_eq!(state.screen_action.take(), Some(copied));
        press(&mut state, KeyCode::Enter);
        draw(&mut state, 20);
        press(&mut state, KeyCode::Down);
        assert_eq!(state.chosen_row(), Some(Heading::Step(5)));
        press(&mut state, KeyCode::Up);
        press(&mut state, KeyCode::Enter);
        draw(&mut state, 20);
        press(&mut state, KeyCode::Up);
        assert_eq!(state.chosen_row(), Some(Heading::Part(5)));
    }

    #[test]
    fn a_part_with_no_command_says_so_and_copies_nothing() {
        let mut state = State::new();
        for event in [
            session_started(),
            prompt_started(1, "00:00.000", "mend the dates"),
            an_edit(2),
            call_finished(3, "00:03.000", "e", "completed", "edited", None, Some(3)),
        ] {
            state.take_event(event);
        }
        draw(&mut state, 20);
        press(&mut state, KeyCode::Tab);
        press(&mut state, KeyCode::Char('c'));
        assert_eq!(state.screen_action, None);
        let note = "There is no command here to copy.";
        assert_eq!(state.note.as_deref(), Some(note));
    }

    #[test]
    fn with_nothing_to_open_the_keys_stay_with_the_writing_area() {
        let mut state = State::new();
        for event in [
            session_started(),
            prompt_started(1, "00:00.000", "hello"),
            reply(2, "00:01.000", "Hello.", 0),
        ] {
            state.take_event(event);
        }
        draw(&mut state, 20);
        press(&mut state, KeyCode::Tab);
        assert_eq!(state.chosen_row(), None);
        assert_eq!(state.note.as_deref(), Some("There is nothing to open yet."));
        press(&mut state, KeyCode::Char('c'));
        assert_eq!(state.text(), "c");
    }

    #[test]
    fn the_chosen_row_comes_into_sight() {
        let mut state = at_work();
        state.change_view(View::Steps);
        let rows = 3;
        draw(&mut state, rows);
        press(&mut state, KeyCode::Tab);
        let mut walked = vec![state.chosen_row().unwrap()];
        for key in [KeyCode::Up; 5].into_iter().chain([KeyCode::Down; 5]) {
            press(&mut state, key);
            draw(&mut state, rows);
            let chosen = state.chosen_row().unwrap();
            let row = state.items.row_of(chosen).unwrap();
            let top = state.top_line();
            assert!((top..top + rows).contains(&row), "{chosen:?} at {row}");
            walked.push(chosen);
        }
        let all: Vec<_> = state.items.headings().collect();
        assert_eq!(all.len(), 6);
        let up = all.iter().rev();
        assert!(walked.iter().eq(up.chain(&all[1..])), "{walked:?}");
    }

    #[test]
    fn tab_starts_from_what_is_in_sight_when_the_user_has_scrolled_up() {
        let mut state = at_work();
        state.change_view(View::Steps);
        draw(&mut state, 3);
        state.scroll_to(0);
        draw(&mut state, 3);
        press(&mut state, KeyCode::Tab);
        assert_eq!(state.chosen_row(), Some(Heading::Step(1)));
    }

    #[test]
    fn a_question_takes_the_keys_from_the_chosen_row() {
        let mut state = at_work();
        press(&mut state, KeyCode::Tab);
        let question = json!({
            "call_id": "call-9", "input_sha256": "a".repeat(64),
            "question": {"kind": "command", "script_files": [], "findings": [{
                "finding": "listed", "effect": "infrastructure_teardown",
                "words": ["terraform", "destroy"]
            }]}
        });
        state.take_event(line(11, "00:05.000", "approval_requested", question));
        assert!(state.question.is_some());
        assert_eq!(state.chosen_row(), None);
        state.question = None;
        assert_eq!(state.chosen_row(), None);
    }

    #[test]
    fn no_row_is_chosen_under_a_page_or_while_a_cut_off_prompt_waits() {
        let mut state = at_work();
        press(&mut state, KeyCode::Tab);
        state.open_page(Page::Keys);
        assert_eq!(state.chosen_row(), None);

        let mut opened = State::new();
        opened.show_earlier(state.lines());
        draw(&mut opened, 20);
        assert!(opened.cut_off.is_some());
        opened.choose(SECOND);
        assert_eq!(opened.chosen_row(), None);
    }

    #[test]
    fn keys_for_the_whole_screen_leave_the_row_chosen() {
        let mut state = at_work();
        press(&mut state, KeyCode::Tab);
        for key in [
            KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::End, KeyModifiers::NONE),
        ] {
            state.take_key(key);
            draw(&mut state, 3);
            assert_eq!(state.chosen_row(), Some(SECOND), "{key:?}");
        }
        assert_eq!(state.view, View::Steps);
    }
}
