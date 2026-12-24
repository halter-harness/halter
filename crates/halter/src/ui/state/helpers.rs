//! What the screen's keys and the session's lines do to its helpers and to the page that lists
//! them.

use std::collections::BTreeMap;

use halter_core::event::Entry;
use halter_core::helper_run::HelperRole;
use ratatui::crossterm::event::KeyCode;

use super::{Page, ScreenAction, State};
use crate::ui::helpers_page::{self, HelpersPage};
use crate::ui::listed_helpers::{ListedHelper, listed_helpers};

impl State {
    /// The roles of the helpers that run now, one for each.
    pub(crate) fn helpers_running(&self) -> Vec<HelperRole> {
        let running = listed_helpers(&self.lines).into_iter();
        running
            .filter(|helper| helper.end.is_none())
            .map(|helper| helper.role)
            .collect()
    }

    /// Whether the helper number `number` runs now.
    pub(crate) fn helper_runs(&self, number: u32) -> bool {
        let helpers = listed_helpers(&self.lines);
        let runs = |helper: &ListedHelper| helper.number == number && helper.end.is_none();
        helpers.iter().any(runs)
    }

    /// Each helper that has ended, by the `seq` of the line that says so.
    pub(crate) fn helpers_that_ended(&self) -> BTreeMap<u64, HelperRole> {
        let helpers = listed_helpers(&self.lines).into_iter();
        helpers
            .filter_map(|helper| Some((helper.end?.seq, helper.role)))
            .collect()
    }

    /// Shows the page of helpers.
    pub(super) fn open_helpers(&mut self) {
        let page = HelpersPage::new(listed_helpers(&self.lines));
        self.open_page(Page::Helpers(Box::new(page)));
    }

    /// Takes in the newest line of the record, when it is about a helper.
    pub(super) fn helper_recorded(&mut self) {
        let newest = self.lines.last().map(|line| &line.entry);
        if let Some(Entry::HelperStarted { .. } | Entry::HelperEnded { .. }) = newest
            && let Some(Page::Helpers(page)) = &mut self.page
        {
            page.changed(listed_helpers(&self.lines));
        }
    }

    /// Takes a key while the page of helpers is shown.
    pub(super) fn key_in_helpers(&mut self, code: KeyCode) {
        self.note = None;
        let Some(Page::Helpers(page)) = &mut self.page else {
            return;
        };
        match page.take_key(code) {
            helpers_page::Asked::Nothing => {}
            helpers_page::Asked::Close => self.page = None,
            helpers_page::Asked::Open(helper) => {
                self.screen_action = Some(ScreenAction::ReadHelper(helper));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use halter_core::session::Event;
    use ratatui::crossterm::event::KeyEvent;

    use super::*;
    use crate::ui::listed_helpers::tests::a_record_with_helpers;

    #[test]
    fn the_page_shows_a_helper_that_starts_and_ends_while_it_is_open() {
        let mut state = State::new();
        let mut lines = a_record_with_helpers().into_iter();
        for line in lines.by_ref().take(5) {
            state.take_event(Event::Recorded(line));
        }
        state.open_helpers();
        assert_eq!(state.helpers_running(), []);

        for (running, ended) in [(vec![HelperRole::Explorer], 0), (Vec::new(), 1)] {
            state.take_event(Event::Recorded(lines.next().unwrap()));

            assert_eq!(state.helpers_running(), running);
            assert_eq!(state.helper_runs(1), !running.is_empty());
            assert!(!state.helper_runs(2));
            assert_eq!(state.helpers_that_ended().len(), ended);
            let shown = HelpersPage::new(listed_helpers(&state.lines));
            assert_eq!(state.page, Some(Page::Helpers(Box::new(shown))));
        }
    }

    #[test]
    fn return_reads_the_chosen_helpers_conversation_and_escape_leaves_the_page() {
        let mut state = State::new();
        state.show_earlier(&a_record_with_helpers());
        for typed in "/helpers".chars() {
            state.take_key(KeyEvent::from(KeyCode::Char(typed)));
        }
        state.take_key(KeyEvent::from(KeyCode::Enter));

        state.take_key(KeyEvent::from(KeyCode::Up));
        state.take_key(KeyEvent::from(KeyCode::Enter));

        let read = state.screen_action.take();
        assert_eq!(read, Some(ScreenAction::ReadHelper(3)));
        state.note = Some("Halter can't show what the helper did.".to_owned());
        state.take_key(KeyEvent::from(KeyCode::Up));
        assert_eq!(state.note, None);
        state.take_key(KeyEvent::from(KeyCode::Esc));
        assert_eq!(state.page, None);
    }
}
