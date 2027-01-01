//! Who may read the pages of one server, and which tabs of the browser have one open.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use crate::ui::page_server::Destination;

/// How long an address that opens a page works.
const CODE_LIFE: Duration = Duration::from_secs(60);

/// How long a tab counts as open after it last said that it shows its page, which it does once a
/// second.
const SHOWN_LASTS: Duration = Duration::from_secs(5);

/// The same for a tab behind another one, or in a window that can't be seen. It says so once a minute,
/// since a browser holds its script back.
const HIDDEN_LASTS: Duration = Duration::from_secs(150);

/// How long a page may take to load again before its tab counts as closed.
const LOADING_LASTS: Duration = Duration::from_secs(30);

/// How long the word of a tab is kept that it was closed, so that what it said before that and comes
/// late doesn't count.
const CLOSED_LASTS: Duration = Duration::from_secs(30);

/// How many tabs are told apart. A person has far fewer, so more come from a program.
const MOST_TABS: usize = 200;

/// Makes a secret that nobody can guess.
pub(super) type NewSecret = fn() -> String;

/// The secrets of one server, and what it knows of the browser's tabs.
///
/// Each `now` is a time of [`Clock::awake`](halter_core::clock::Clock::awake).
pub(super) struct Guests {
    new_secret: NewSecret,
    /// What a browser that may read the pages sends with each request.
    cookie: String,
    /// What a tab that may change something sends with that. A browser sends a cookie to every port
    /// of this machine, so a server at another one can learn the cookie, but never this.
    tab_secret: String,
    /// The one-time codes that were given out.
    codes: HashMap<String, Invitation>,
    /// The tabs by their page and their own names.
    tabs: HashMap<(String, String), Tab>,
}

impl fmt::Debug for Guests {
    /// Leaves out the cookie, the secret of the tabs and the one-time codes.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Guests")
            .field("codes", &self.codes.len())
            .field("tabs", &self.tabs)
            .finish_non_exhaustive()
    }
}

/// What a one-time code leads to.
struct Invitation {
    to: Destination,
    ends: Duration,
    /// Whether a browser is on its way with it, as far as Halter knows.
    is_expected: bool,
}

/// What a tab said last.
#[derive(Debug)]
struct Tab {
    state: TabState,
    /// Its count of what it has said.
    said: u32,
    /// When its word no longer counts.
    ends: Duration,
}

/// What a tab says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum TabState {
    /// The user can see the page.
    Shown,
    /// The page is there, behind something else.
    Hidden,
    /// The tab is loading the page, under a new name.
    Loading,
    /// The page has left the tab.
    Closed,
}

impl TabState {
    /// The state that the address of a request names so.
    pub(super) fn named(name: &str) -> Option<TabState> {
        match name {
            "shown" => Some(TabState::Shown),
            "hidden" => Some(TabState::Hidden),
            _ => None,
        }
    }

    fn lasts(self) -> Duration {
        match self {
            TabState::Shown => SHOWN_LASTS,
            TabState::Hidden => HIDDEN_LASTS,
            TabState::Loading => LOADING_LASTS,
            TabState::Closed => CLOSED_LASTS,
        }
    }
}

impl Guests {
    pub(super) fn new(new_secret: NewSecret) -> Guests {
        Guests {
            new_secret,
            cookie: new_secret(),
            tab_secret: new_secret(),
            codes: HashMap::new(),
            tabs: HashMap::new(),
        }
    }

    pub(super) fn cookie(&self) -> &str {
        &self.cookie
    }

    pub(super) fn tab_secret(&self) -> &str {
        &self.tab_secret
    }

    /// A code that lets one browser in, once, to where `to` is.
    pub(super) fn invite(&mut self, to: &Destination, now: Duration) -> String {
        self.codes.retain(|_, invitation| invitation.ends > now);
        let code = (self.new_secret)();
        let invitation = Invitation {
            to: to.clone(),
            ends: now + CODE_LIFE,
            is_expected: true,
        };
        self.codes.insert(code.clone(), invitation);
        code
    }

    /// Where `code` leads, which it does only once. A tab now loads the page there.
    pub(super) fn let_in(&mut self, code: &str, now: Duration) -> Option<Destination> {
        let Invitation { to, ends, .. } = self.codes.remove(code)?;
        if ends <= now {
            return None;
        }
        self.told(&to.page, code, 0, TabState::Loading, now);
        Some(to)
    }

    /// Notes that no browser may come to `page` for now. One that comes late is let in all the same.
    pub(super) fn expect_nobody(&mut self, page: &str) {
        for invitation in self.codes.values_mut() {
            invitation.is_expected &= invitation.to.page != page;
        }
    }

    /// Whether a browser is on its way to `page`.
    pub(super) fn expects_one(&self, page: &str, now: Duration) -> bool {
        let mut codes = self.codes.values();
        codes.any(|code| code.is_expected && code.to.page == page && code.ends > now)
    }

    /// Notes what `tab` says of itself and `page`, unless it has said something since. `said` counts
    /// what it says.
    pub(super) fn told(
        &mut self,
        page: &str,
        tab: &str,
        said: u32,
        state: TabState,
        now: Duration,
    ) {
        self.forget_silent_tabs(now);
        let key = (page.to_owned(), tab.to_owned());
        if self.tabs.get(&key).is_some_and(|tab| tab.said >= said) {
            return;
        }
        if matches!(state, TabState::Shown | TabState::Hidden) {
            // This is the tab that was loading the page.
            self.tabs
                .retain(|(open, _), tab| open != page || tab.state != TabState::Loading);
        }
        if self.tabs.len() < MOST_TABS || self.tabs.contains_key(&key) {
            let ends = now + state.lasts();
            self.tabs.insert(key, Tab { state, said, ends });
        }
    }

    /// Whether `page` is open in a tab, or on its way into one.
    pub(super) fn has_open(&mut self, page: &str, now: Duration) -> bool {
        self.forget_silent_tabs(now);
        let mut tabs = self.tabs.iter();
        tabs.any(|((open, _), tab)| open == page && tab.state != TabState::Closed)
            || self.expects_one(page, now)
    }

    fn forget_silent_tabs(&mut self, now: Duration) {
        self.tabs.retain(|_, tab| tab.ends > now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_secret_is_in_the_debug_output() {
        let mut guests = Guests::new(|| "made-up-secret".to_owned());
        guests.invite(&Destination::document("report"), Duration::ZERO);

        let printed = format!("{guests:?}");

        assert!(printed.contains("codes: 1"), "{printed}");
        assert!(!printed.contains("made-up-secret"), "{printed}");
    }

    #[test]
    fn a_program_that_makes_up_tabs_pushes_no_real_one_out() {
        let mut guests = Guests::new(|| "made up".to_owned());
        let start = Duration::ZERO;
        guests.told("report", "the user's", 1, TabState::Shown, start);
        for number in 1..MOST_TABS {
            guests.told("many", &number.to_string(), 1, TabState::Hidden, start);
        }
        guests.told("one more", "a", 1, TabState::Shown, start);
        assert!(!guests.has_open("one more", start));

        let later = SHOWN_LASTS / 2;
        guests.told("report", "the user's", 2, TabState::Shown, later);
        assert!(guests.has_open("report", SHOWN_LASTS));
        // There is room again once one has gone.
        let gone = later + SHOWN_LASTS;
        guests.told("one more", "a", 1, TabState::Shown, gone);
        assert!(guests.has_open("one more", gone));
        assert!(!guests.has_open("report", gone));
    }
}
