//! What the screen's keys do with the project's pages.

use halter_core::page_store::PageList;
use ratatui::crossterm::event::KeyCode;

use super::{Action, Page, ScreenAction, State};
use crate::ui::pages_page::{self, Copy, Edited, Here, PagesAsk, PagesPage, WayIn};

impl State {
    pub(super) fn ask_of_pages(&mut self, ask: PagesAsk) {
        self.screen_action = Some(ScreenAction::Pages(ask));
    }

    /// Shows the project's pages as they are now, in place of what the page of them showed or on a new
    /// one.
    pub(crate) fn show_pages(&mut self, list: PageList, here: Here) {
        match self.pages_page() {
            Some(page) => page.changed(list),
            None => self.open_page(Page::Pages(Box::new(PagesPage::new(list, here)))),
        }
    }

    fn pages_page(&mut self) -> Option<&mut PagesPage> {
        if let Some(Page::Pages(page)) = &mut self.page {
            Some(page)
        } else {
            None
        }
    }

    /// Asks the user whether `copy` may go to its place.
    pub(crate) fn ask_about_copy(&mut self, copy: Copy) {
        if let Some(page) = self.pages_page() {
            page.ask_about(copy);
        }
    }

    /// Asks the user which text the file of a page is to have.
    pub(crate) fn ask_which_text(&mut self, edited: Edited) {
        if let Some(page) = self.pages_page() {
            page.ask_which(edited);
        }
    }

    /// Says with `title` why what the user wrote is not in the page's file, and where it is.
    pub(crate) fn say_unwritten(&mut self, title: String, edited: Edited) {
        if let Some(page) = self.pages_page() {
            page.say_unwritten(title, edited);
        }
    }

    /// Says `words` under `title` on the page of the project's pages. Returns whether there is room for
    /// it, which there is not while the user types there or is asked something.
    pub(crate) fn tell_on_pages(&mut self, title: &str, words: &str) -> bool {
        self.pages_page()
            .is_some_and(|page| page.tell(title, words))
    }

    /// Shows the user the way in to the page they are on.
    pub(crate) fn lead_to_page(&mut self, way_in: WayIn) {
        if let Some(page) = self.pages_page() {
            page.lead(way_in);
        }
    }

    /// Takes a key while the project's pages are shown.
    pub(super) fn key_in_pages(&mut self, code: KeyCode) -> Option<Action> {
        self.note = None;
        match self.pages_page()?.take_key(code) {
            pages_page::Asked::Nothing => {}
            pages_page::Asked::Close => self.page = None,
            pages_page::Asked::Open(it) => {
                self.note = Some(it.opening().to_owned());
                return Some(Action::Open(it));
            }
            pages_page::Asked::Do(ask) => self.ask_of_pages(ask),
            pages_page::Asked::Say(what) => self.note = Some(what.to_owned()),
        }
        None
    }
}
