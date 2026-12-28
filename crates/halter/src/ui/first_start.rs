//! The screen before the first session, where the user picks the model that Halter starts with.

use std::io;
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, Ordering};

use halter_core::clock::Clock;
use halter_core::key_store::KeyStore;
use halter_core::sandbox_setting::SandboxSetting;
use jiff::Timestamp;
use ratatui::crossterm::event::KeyEvent;
use ratatui::crossterm::event::{
    self, Event as TerminalEvent, KeyCode, KeyEventKind, KeyModifiers,
};
use tokio::runtime::Handle;

use crate::hub_work::{HubWork, Loading};
use crate::key_test::KeyTest;
use crate::model_choices::{ModelChoices, Picked};
use crate::open_models::DownloadsHere;
use crate::ui::driver::{FRAME, input_came, wait_for_the_terminal};
use crate::ui::item_lines::plain;
use crate::ui::model_page::{Asked, ModelPage};
use crate::ui::screen::draw_first_start;
use crate::ui::session_picker::Look;
use crate::ui::terminal::Screen;

/// What the screen needs of the machine it runs on.
pub(crate) struct Machine<'a, Find: Fn() -> (ModelChoices, Option<String>)> {
    /// Finds the models there are, with a sentence on what could not be read, if anything.
    pub(crate) find: Find,
    /// Where a pasted key is saved, or none when Halter can't store one.
    pub(crate) store: Option<KeyStore>,
    /// Whether the session has a cost cap, which only a model with known prices can keep.
    pub(crate) has_cost_cap: bool,
    /// The sandbox of the first session.
    pub(crate) setting: SandboxSetting,
    /// What the screen's thread waits on for a provider's answer.
    pub(crate) runtime: &'a Handle,
}

/// The screen and where the user is on it.
pub(crate) struct FirstStart {
    page: ModelPage,
    /// The project's folder, as a person writes it.
    folder: String,
    /// The first line of the page in sight.
    top: usize,
    /// What came of the last key, a sentence or two.
    note: Option<String>,
    key_test: Option<KeyTest>,
    /// What runs of the questions to Hugging Face and of the downloads from there.
    hub: HubWork,
    loading: Option<Loading>,
}

/// What a key comes to.
#[derive(Debug, PartialEq)]
enum Ends {
    /// Halter starts with this model.
    With(Box<Picked>),
    /// The user leaves.
    WithNothing,
}

impl FirstStart {
    pub(crate) fn new(folder: String, found: (ModelChoices, Option<String>)) -> FirstStart {
        let (choices, note) = found;
        FirstStart {
            page: ModelPage::before_the_first_session(choices),
            folder,
            top: 0,
            note,
            key_test: None,
            hub: HubWork::new(),
            loading: None,
        }
    }

    /// The downloads that go on once a session is there.
    pub(crate) fn into_downloads(self) -> HubWork {
        self.hub
    }

    /// Shows the screen until the user picks a model or leaves, or `stop` is set. Returns the
    /// model, if one was picked. Fails when the terminal does, as one that was closed.
    pub(crate) fn run<Find: Fn() -> (ModelChoices, Option<String>)>(
        &mut self,
        screen: &mut Screen,
        look: &Look,
        clock: &impl Clock,
        machine: &Machine<Find>,
        stop: &AtomicBool,
    ) -> io::Result<Option<Box<Picked>>> {
        let mut changed = true;
        while !stop.load(Ordering::Relaxed) {
            changed |= self.take_tested_key(machine);
            changed |= self.take_hub_news(machine, clock.now());
            if changed {
                screen.draw(|frame| self.draw(frame, look, clock.now()))?;
                changed = false;
            }
            wait_for_the_terminal(io::stdin().as_fd(), FRAME)?;
            while input_came()? {
                changed = true;
                let ends = match event::read()? {
                    TerminalEvent::Key(key) => self.take_key_at(key, clock.now(), machine),
                    TerminalEvent::Paste(text) => {
                        self.page.take_paste(&text);
                        None
                    }
                    TerminalEvent::Mouse(_)
                    | TerminalEvent::Resize(..)
                    | TerminalEvent::FocusGained
                    | TerminalEvent::FocusLost => None,
                };
                match ends {
                    None => {}
                    Some(Ends::With(picked)) => return Ok(Some(picked)),
                    Some(Ends::WithNothing) => return Ok(None),
                }
            }
        }
        Ok(None)
    }

    pub(crate) fn draw(&mut self, frame: &mut ratatui::Frame, look: &Look, now: Timestamp) {
        let note = self.note.as_deref();
        self.top = draw_first_start(
            frame,
            &mut self.page,
            self.top,
            &self.folder,
            note,
            look,
            now,
        );
    }

    /// Takes a key that came at `now`.
    fn take_key_at<Find: Fn() -> (ModelChoices, Option<String>)>(
        &mut self,
        key: KeyEvent,
        now: Timestamp,
        machine: &Machine<Find>,
    ) -> Option<Ends> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return matches!(key.code, KeyCode::Char('c' | 'd')).then_some(Ends::WithNothing);
        }
        if !self.page.takes_key_at(key.code, now) {
            return None;
        }
        self.note = None;
        let asked = self.page.take_key(key.code);
        if !self.page.is_testing_a_key() {
            self.key_test = None;
        }
        if !self.page.waits_for_the_hub() {
            self.hub.stop_asking();
        }
        match asked {
            // There is no profile file yet that the user could open.
            Asked::Nothing | Asked::Edit => {}
            Asked::Close => return Some(Ends::WithNothing),
            Asked::Use(picked) if machine.has_cost_cap && picked.prices.is_none() => {
                self.note = Some(format!(
                    "The cost cap needs prices, and none are known for {}.",
                    plain(&picked.profile.model.id)
                ));
            }
            Asked::Use(picked) => return Some(Ends::With(picked)),
            Asked::FindAgain => self.look_again(machine),
            Asked::LookAgain => {
                self.look_again(machine);
                self.page = self.page.clone().with_looked();
            }
            Asked::TestKey(of, key) => {
                self.key_test = Some(KeyTest::start(machine.runtime, of, key));
            }
            Asked::Hub(ask) => self.hub.ask(machine.runtime, machine.setting, ask),
            Asked::Download(ask) => {
                if let Err(why) = self.hub.download(machine.runtime, machine.setting, ask) {
                    self.note = self.page.say_of_the_download(why);
                }
                self.set_loading(now);
                self.look_at_downloads_again();
            }
            Asked::NotInSight => {
                self.note = Some("Make the window bigger to answer this.".to_owned());
            }
        }
        None
    }

    fn look_again<Find: Fn() -> (ModelChoices, Option<String>)>(
        &mut self,
        machine: &Machine<Find>,
    ) {
        let (choices, problem) = (machine.find)();
        self.page = ModelPage::before_the_first_session(choices);
        self.page.set_loading(self.loading.clone());
        self.note = problem;
    }

    /// Takes in what Hugging Face answered and how far the download is. Returns whether the screen
    /// changed.
    fn take_hub_news<Find: Fn() -> (ModelChoices, Option<String>)>(
        &mut self,
        machine: &Machine<Find>,
        now: Timestamp,
    ) -> bool {
        let answer = self.hub.answer(machine.runtime);
        let mut changed = answer.is_some();
        if let Some(answer) = answer {
            self.page.take_hub_answer(answer);
        }
        changed |= self.set_loading(now);
        let Some(ended) = self.hub.ended(machine.runtime) else {
            return changed;
        };
        self.set_loading(now);
        self.look_at_downloads_again();
        match ended {
            Ok(came) => {
                if self.page.a_model_came() {
                    let place = self.page.place();
                    self.look_again(machine);
                    self.page.go_back_to(&place);
                }
                self.note.get_or_insert(came.in_short());
            }
            Err(why) => self.note = self.page.say_of_the_download(why),
        }
        true
    }

    /// Notes how far the download is at `now`, and says whether that changed.
    fn set_loading(&mut self, now: Timestamp) -> bool {
        let loading = self.hub.loading(now);
        let changed = loading != self.loading;
        self.page.set_loading(loading.clone());
        self.loading = loading;
        changed
    }

    fn look_at_downloads_again(&mut self) {
        let now = self.page.downloads();
        if let Some(now) = now.and_then(DownloadsHere::looked_at_again) {
            self.page.set_downloads(now);
        }
    }

    /// Saves the key that its provider has answered about, when it takes it, and shows that
    /// provider's models. Returns whether the screen changed.
    fn take_tested_key<Find: Fn() -> (ModelChoices, Option<String>)>(
        &mut self,
        machine: &Machine<Find>,
    ) -> bool {
        let Some(test) = self.key_test.take_if(|test| test.is_done()) else {
            return false;
        };
        let name = test.provider().name;
        let saved = machine
            .store
            .as_ref()
            .ok_or_else(|| "Halter has no place to save a key.".to_owned())
            .and_then(|store| test.finish(machine.runtime, store));
        if let Err(why) = saved {
            self.page.key_not_saved(why);
            return true;
        }
        self.look_again(machine);
        self.page.open_provider(name);
        self.note
            .get_or_insert_with(|| format!("The key for {name} is saved."));
        true
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use halter_models::KNOWN_PROVIDERS;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use tokio::runtime::{Builder, Runtime};

    use super::*;
    use crate::hub_work::HubAnswer;
    use crate::hub_work::tests::made_up_came;
    use crate::local_models::WhyNot;
    use crate::model_choices::PickedFor;
    use crate::model_choices::tests::{
        made_up_choices_with_keys_to_add, made_up_choices_with_servers,
    };
    use crate::open_models::tests::{made_up_downloads, made_up_offer};
    use crate::ui::glyphs::Glyphs;
    use crate::ui::key_names::MAC;
    use crate::ui::screen_fixture::{assert_fixture, text};
    use crate::ui::theme::DARK;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(1_798_034_700 + second).unwrap()
    }

    /// What is there before the first session: no model was used yet.
    fn found() -> ModelChoices {
        ModelChoices {
            used: Vec::new(),
            ..made_up_choices_with_keys_to_add()
        }
    }

    fn started(choices: ModelChoices) -> FirstStart {
        FirstStart::new("~/code/dates".to_owned(), (choices, None))
    }

    fn drawn(start: &mut FirstStart, width: u16, height: u16, now: Timestamp) -> Buffer {
        let look = Look {
            theme: DARK,
            glyphs: Glyphs::Unicode,
            keys: MAC,
            time_zone: jiff::tz::TimeZone::UTC,
        };
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| start.draw(frame, &look, now))
            .unwrap();
        terminal.backend().buffer().clone()
    }

    fn runtime() -> Runtime {
        Builder::new_current_thread().build().unwrap()
    }

    /// Presses `codes`, a second apart, with a draw before each. Returns what the last one ends
    /// the screen with, if anything.
    fn press<Find: Fn() -> (ModelChoices, Option<String>)>(
        start: &mut FirstStart,
        machine: &Machine<Find>,
        codes: &[KeyCode],
    ) -> Option<Ends> {
        let mut ends = None;
        for (second, code) in (0..).zip(codes) {
            assert_eq!(ends, None, "a key came after the end");
            drawn(start, 100, 30, at(second));
            ends = start.take_key_at(KeyEvent::from(*code), at(second + 1), machine);
        }
        ends
    }

    #[test]
    fn the_first_start_shows_what_there_is_to_start_with() {
        for (size, columns, rows) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let screen = drawn(&mut started(found()), columns, rows, at(0));
            assert_fixture(&format!("first-start{size}"), &screen);
            let nothing = ModelChoices {
                providers: Vec::new(),
                ..found()
            };
            let screen = drawn(&mut started(nothing), columns, rows, at(0));
            assert_fixture(&format!("first-start-nothing{size}"), &screen);
        }
        let screen = text(&drawn(
            &mut started(ModelChoices::default()),
            100,
            30,
            at(0),
        ));
        assert!(screen.contains("OPENAI_API_KEY"), "{screen}");
        assert!(!screen.contains("see its models"), "{screen}");
        assert!(!screen.contains("choose a provider"), "{screen}");
        let mut with_every_key = found();
        with_every_key.keys_to_add.providers.clear();
        let screen = text(&drawn(&mut started(with_every_key), 100, 30, at(0)));
        assert!(screen.contains("see its models"), "{screen}");
        // The narrowest window with room for whole sentences.
        for (width, is_whole) in [(75, false), (76, true)] {
            let screen = text(&drawn(&mut started(found()), width, 30, at(0)));
            assert_eq!(
                screen.contains("show what Halter looked at"),
                is_whole,
                "{screen}"
            );
        }
        let screen = text(&drawn(&mut started(found()), 39, 12, at(0)));
        assert!(screen.contains("Make the window bigger"), "{screen}");
    }

    #[test]
    fn the_picked_model_starts_halter_and_escape_leaves() {
        let runtime = runtime();
        let machine = Machine {
            find: || panic!("nothing asks to look again"),
            store: None,
            setting: SandboxSetting::Os,
            has_cost_cap: false,
            runtime: runtime.handle(),
        };
        let open = [KeyCode::Enter, KeyCode::Enter];
        let Some(Ends::With(picked)) = press(&mut started(found()), &machine, &open) else {
            panic!("a model was picked");
        };
        assert_eq!(picked.profile.model.id, "claude-example-5");
        assert_eq!(picked.counts, PickedFor::NewSessionsToo);

        let away = [KeyCode::Enter, KeyCode::Esc, KeyCode::Esc];
        let ends = press(&mut started(found()), &machine, &away);
        assert_eq!(ends, Some(Ends::WithNothing));
        for letter in ['c', 'd'] {
            let key = KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);
            let ends = started(found()).take_key_at(key, at(0), &machine);
            assert_eq!(ends, Some(Ends::WithNothing));
        }
        // No other letter with control does what it does alone.
        let key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
        assert_eq!(started(found()).take_key_at(key, at(0), &machine), None);
        let mut key = KeyEvent::from(KeyCode::Esc);
        key.kind = KeyEventKind::Release;
        assert_eq!(started(found()).take_key_at(key, at(0), &machine), None);
    }

    #[test]
    fn a_model_that_is_asked_about_each_time_starts_nothing() {
        let runtime = runtime();
        let with_servers = || ModelChoices {
            used: Vec::new(),
            ..made_up_choices_with_servers()
        };
        let machine = Machine {
            find: || (with_servers(), None),
            store: None,
            setting: SandboxSetting::Os,
            has_cost_cap: false,
            runtime: runtime.handle(),
        };
        let mut start = started(with_servers());
        let to_the_server = [KeyCode::Down, KeyCode::Down, KeyCode::Enter];
        press(&mut start, &machine, &to_the_server);
        let cloud: Vec<_> = "cloud".chars().map(KeyCode::Char).collect();
        press(&mut start, &machine, &cloud);
        assert_eq!(press(&mut start, &machine, &[KeyCode::Enter]), None);
        let screen = text(&drawn(&mut start, 100, 30, at(10)));
        assert!(screen.contains("no, not to start with"), "{screen}");
        assert!(screen.contains("/model changes to this one"), "{screen}");
        assert!(!screen.contains("start with this model"), "{screen}");
    }

    #[test]
    fn a_model_without_prices_can_not_keep_a_cost_cap() {
        let runtime = runtime();
        let machine = Machine {
            find: || panic!("nothing asks to look again"),
            store: None,
            setting: SandboxSetting::Os,
            has_cost_cap: true,
            runtime: runtime.handle(),
        };
        // The newest model of DeepSeek has no prices in its list, and the first one has.
        let to_deepseek = [KeyCode::Down, KeyCode::Enter];
        let mut start = started(found());
        press(&mut start, &machine, &to_deepseek);
        let new: Vec<_> = "new".chars().map(KeyCode::Char).collect();
        press(&mut start, &machine, &new);
        assert_eq!(press(&mut start, &machine, &[KeyCode::Enter]), None);
        let note = "The cost cap needs prices, and none are known for deepseek-new.";
        assert_eq!(start.note.as_deref(), Some(note));

        let mut start = started(found());
        press(&mut start, &machine, &to_deepseek);
        let ends = press(&mut start, &machine, &[KeyCode::Enter]);
        assert!(matches!(ends, Some(Ends::With(_))), "{ends:?}");
    }

    #[test]
    fn a_server_without_a_usable_model_is_not_called_ready() {
        let mut choices = made_up_choices_with_servers();
        choices.used.clear();
        choices.providers.drain(..2);
        for model in &mut choices.providers[0].models {
            model.on_this_machine.as_mut().unwrap().cannot = Some(WhyNot::NotLoaded);
        }
        choices.providers.truncate(1);
        let screen = text(&drawn(&mut started(choices), 100, 30, at(0)));
        assert!(!screen.contains("ready to use"), "{screen}");
        assert!(screen.contains("a server's list says why"), "{screen}");
    }

    #[test]
    fn looking_again_shows_what_is_there_now() {
        let runtime = runtime();
        let looks = Cell::new(0);
        let machine = Machine {
            find: || {
                looks.set(looks.get() + 1);
                (found(), Some("The stored keys can't be used.".to_owned()))
            },
            store: None,
            setting: SandboxSetting::Os,
            has_cost_cap: false,
            runtime: runtime.handle(),
        };
        let mut start = started(ModelChoices::default());
        press(
            &mut start,
            &machine,
            &[KeyCode::Char('w'), KeyCode::Char('r')],
        );
        assert_eq!(looks.get(), 1);
        let screen = text(&drawn(&mut start, 100, 30, at(5)));
        assert!(screen.contains("What Halter looked at"), "{screen}");
        assert!(screen.contains("can't be used."), "{screen}");
        press(&mut start, &machine, &[KeyCode::Esc]);
        let screen = text(&drawn(&mut start, 100, 30, at(5)));
        assert!(screen.contains("Anthropic"), "{screen}");
        assert!(!screen.contains("can't be used."), "{screen}");
    }

    #[test]
    fn a_pasted_key_is_saved_once_its_provider_takes_it() {
        let runtime = runtime();
        let home = std::env::temp_dir().join(format!("halter-first-start-{}", std::process::id()));
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let machine = Machine {
            find: || (found(), None),
            store: Some(KeyStore::in_a_file(&home)),
            setting: SandboxSetting::Os,
            has_cost_cap: false,
            runtime: runtime.handle(),
        };
        let mut start = started(found());
        assert!(!start.take_tested_key(&machine), "no key is tested");
        start.key_test = Some(KeyTest::that_never_ends(runtime.handle()));
        assert!(!start.take_tested_key(&machine), "there is no answer yet");
        assert!(start.key_test.is_some());

        start.key_test = Some(KeyTest::accepted(&runtime, &KNOWN_PROVIDERS[0]));
        assert!(start.take_tested_key(&machine));
        assert!(home.join("keys.json").exists());
        let screen = text(&drawn(&mut start, 100, 30, at(5)));
        assert!(screen.contains("Models from Anthropic"), "{screen}");
        assert!(
            screen.contains("The key for Anthropic is saved."),
            "{screen}"
        );
        std::fs::remove_dir_all(&home).unwrap();

        // Without a place for it the page says why it was not saved.
        let machine = Machine {
            find: || (found(), None),
            store: None,
            setting: SandboxSetting::Os,
            has_cost_cap: false,
            runtime: runtime.handle(),
        };
        let mut start = started(found());
        press(&mut start, &machine, &[KeyCode::Down; 2]);
        press(&mut start, &machine, &[KeyCode::Enter; 2]);
        start.page.take_paste("made-up-key");
        // As the send key does, with the answer here already.
        start.page.take_key(KeyCode::Enter);
        // A key that does nothing there leaves the test running.
        start.key_test = Some(KeyTest::that_never_ends(runtime.handle()));
        assert_eq!(press(&mut start, &machine, &[KeyCode::Up]), None);
        assert!(start.key_test.is_some());
        start.key_test = Some(KeyTest::accepted(&runtime, &KNOWN_PROVIDERS[1]));
        assert!(start.take_tested_key(&machine));
        let screen = text(&drawn(&mut start, 100, 30, at(5)));
        assert!(screen.contains("no place to save a key"), "{screen}");
        assert_eq!(press(&mut start, &machine, &[KeyCode::Esc]), None);
    }

    #[test]
    fn a_model_is_looked_at_and_downloaded_before_the_first_session() {
        let runtime = runtime();
        let with_downloads = || ModelChoices {
            downloads: Some(made_up_downloads()),
            ..found()
        };
        let machine = Machine {
            find: || (with_downloads(), None),
            store: None,
            setting: SandboxSetting::Os,
            has_cost_cap: false,
            runtime: runtime.handle(),
        };
        let mut start = started(with_downloads());
        assert!(!start.take_hub_news(&machine, at(0)), "nothing was asked");
        press(&mut start, &machine, &[KeyCode::Down; 5]);
        press(&mut start, &machine, &[KeyCode::Up, KeyCode::Enter]);
        let screen = text(&drawn(&mut start, 100, 30, at(5)));
        assert!(screen.contains("Download an open model"), "{screen}");

        let answer = HubAnswer::Looked(Ok(Box::new(made_up_offer())));
        start.hub = HubWork::that_is_done(&runtime, Some(answer), None);
        assert!(start.take_hub_news(&machine, at(6)));
        let screen = text(&drawn(&mut start, 100, 30, at(6)));
        assert!(screen.contains("Download Example-Coder-30B?"), "{screen}");

        // The end of a download does not take the user away from what they look at.
        start.hub = HubWork::that_is_done(&runtime, None, Some(Ok(made_up_came())));
        assert!(start.take_hub_news(&machine, at(7)));
        let screen = text(&drawn(&mut start, 100, 30, at(7)));
        assert!(screen.contains("Download Example-Coder-30B?"), "{screen}");
        assert!(screen.contains("Example-Coder-30B is ready."), "{screen}");

        // Once they leave it, the lists are found again.
        press(&mut start, &machine, &[KeyCode::Esc]);
        let screen = text(&drawn(&mut start, 100, 30, at(7)));
        assert!(screen.contains("Choose a model"), "{screen}");

        press(&mut start, &machine, &[KeyCode::Down; 5]);
        press(&mut start, &machine, &[KeyCode::Up, KeyCode::Enter]);
        start.hub = HubWork::that_is_done(&runtime, None, Some(Err("It stopped.".to_owned())));
        assert!(start.take_hub_news(&machine, at(8)));
        let screen = text(&drawn(&mut start, 100, 30, at(8)));
        assert!(screen.contains("It stopped."), "{screen}");

        // On the first list a model that came is shown at once.
        start.hub = HubWork::that_is_done(&runtime, None, Some(Ok(made_up_came())));
        assert!(start.take_hub_news(&machine, at(9)));
        let screen = text(&drawn(&mut start, 100, 30, at(9)));
        assert!(screen.contains("Choose a model"), "{screen}");
        assert!(screen.contains("Example-Coder-30B is ready."), "{screen}");
    }

    #[test]
    fn a_question_stays_until_the_page_no_longer_waits_and_a_download_is_new_once() {
        let runtime = runtime();
        let with_downloads = || ModelChoices {
            downloads: Some(made_up_downloads()),
            ..found()
        };
        let machine = Machine {
            find: || (with_downloads(), None),
            store: None,
            // With the sandbox it would read the stored keys of the user who runs the test.
            setting: SandboxSetting::Outside,
            has_cost_cap: false,
            runtime: runtime.handle(),
        };
        let mut start = started(with_downloads());
        press(&mut start, &machine, &[KeyCode::Down; 5]);
        press(&mut start, &machine, &[KeyCode::Up, KeyCode::Enter]);
        press(&mut start, &machine, &[KeyCode::Enter]);
        assert!(start.page.waits_for_the_hub());
        let answered = || {
            let answer = HubAnswer::Looked(Ok(Box::new(made_up_offer())));
            HubWork::that_is_done(&runtime, Some(answer), Some(Ok(made_up_came())))
        };
        start.hub = answered();
        press(&mut start, &machine, &[KeyCode::Down]);
        assert!(start.hub.answer(runtime.handle()).is_some());
        start.hub = answered();
        assert!(start.set_loading(at(5)));
        assert!(!start.set_loading(at(5)));
        press(&mut start, &machine, &[KeyCode::Esc]);
        assert!(start.hub.answer(runtime.handle()).is_none());
    }
}
