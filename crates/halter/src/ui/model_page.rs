//! The page where the user picks the model that the session goes on with.

mod add_key;
mod get_model;
mod local_list;
pub(crate) mod offer_page;
mod question;
pub(crate) mod switch;

use std::ops::Range;

use halter_core::model::Provider;
use halter_core::model_list::ToolCalls;
use halter_core::peak_hours::{Day, PeakHours};
use halter_core::profile::{ModelSettings, Prices, Profile};
use halter_models::NO_TOOL_CALLS;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::hub_work::{DownloadAsk, HubAnswer, HubAsk, Loading};
use crate::key_test::KeyToAdd;
use crate::local_models::{Asks, WhyNot};
use crate::model_choices::{
    KeyPlace, LastUsed, ModelChoice, ModelChoices, OfNewSessions, Picked, PickedFor,
    ProviderChoice, is_one_model,
};
use crate::open_models::DownloadsHere;
use crate::pasted_key::PastedKey;
use crate::ui::columns::{Column, Value, laid_out};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, pieces, plain, token_count, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::model_page::add_key::AddKey;
use crate::ui::model_page::get_model::{Around, GetModel};
use crate::ui::model_page::question::Question;
use crate::ui::note_words::day_of;
use crate::ui::theme::{Theme, marks};

/// Why a model that a provider has may be missing here.
const HIDDEN: &str = "Models without tool calling are hidden, because Halter needs it.";

/// What the page says of a change of effort alone.
const EFFORT_COSTS: &str = "Another reasoning effort can empty the prompt cache, and then the \
                            next request costs more.";

/// What the page says where the user picks the advisor.
const WHAT_THE_ADVISOR_IS: &str = "Pick a stronger model than the session's. Its provider gets your \
                                   messages, what ran and a diff of what changed.";

/// The models to choose from, and the row the user is on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelPage {
    picks_for: PicksFor,
    choices: ModelChoices,
    /// The row the keys act on: a model used before, a provider below those, or the way to another
    /// one at the end.
    chosen: usize,
    /// The list that is searched, when one is.
    search: Option<Search>,
    /// Where the user gives Halter a key, when that stands in place of the lists.
    add_key: Option<AddKey>,
    account: Option<AccountPick>,
    /// Where the user finds a model to download, when that stands in place of the lists.
    get_model: Option<GetModel>,
    /// The download that runs, as it was last looked at.
    loading: Option<Loading>,
    /// Whether a model came since the lists were made.
    lacks_a_model: bool,
    /// What the user has to agree to first, which stands in place of all else.
    question: Option<Question>,
    /// Why the session takes no prompt, in a sentence or two, when it takes none.
    pub(super) held: Option<String>,
}

/// What the model is for that the user picks.
#[derive(Debug, Clone, PartialEq)]
enum PicksFor {
    /// The open session, which goes by this profile.
    Session(Profile),
    /// The first session, and so new ones.
    FirstSession,
    /// The advisor of sessions.
    Advisor(BesideTheAdvisor),
}

/// The models that the page names while the user picks an advisor.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct BesideTheAdvisor {
    /// The one that the open session goes by, or none before its first line is there.
    pub(crate) session: Option<ModelSettings>,
    /// The advisor that the policy file names now, when its profile can be read.
    pub(crate) advisor: Option<ModelSettings>,
}

/// The credential to use for a model the user chose.
#[derive(Debug, Clone, PartialEq)]
struct AccountPick {
    choice: Box<ModelChoice>,
    counts: PickedFor,
    accounts: Vec<String>,
    /// The environment variables that have a key for this model's address.
    variables: Vec<String>,
    add: Option<&'static str>,
    chosen: usize,
}

/// One row of the list of credentials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyRow<'a> {
    /// The saved key of this name.
    Saved(&'a str),
    /// The key in this environment variable.
    Variable(&'a str),
    /// The row that adds a key for this provider.
    Add(&'static str),
}

impl AccountPick {
    fn rows(&self) -> Vec<KeyRow<'_>> {
        let saved = self.accounts.iter().map(|name| KeyRow::Saved(name));
        saved
            .chain(self.variables.iter().map(|name| KeyRow::Variable(name)))
            .chain(self.add.map(KeyRow::Add))
            .collect()
    }
}

/// A list of models with what the user typed to make it shorter.
#[derive(Debug, Clone, PartialEq)]
struct Search {
    /// What the page is called.
    title: String,
    of: Of,
    models: Vec<ModelChoice>,
    typed: String,
    /// The places in `models` of those that match.
    found: Vec<usize>,
    /// The place in `found` that the keys act on.
    chosen: usize,
    /// Whether the user went to the list, where a letter can be a key of its own.
    in_list: bool,
}

/// Whose models a list has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    /// Those of all providers and servers.
    All,
    /// Those of one hosted provider.
    Provider,
    /// Those of a server on this machine, also what Halter can't work with.
    Server,
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// To close the page.
    Close,
    /// To go on with this model.
    Use(Box<Picked>),
    /// To test this key for this provider, and to store it when it works.
    TestKey(KeyToAdd, PastedKey),
    /// To refresh the model list.
    FindAgain,
    /// To ask this of Hugging Face, and to give the answer to `take_hub_answer`.
    Hub(HubAsk),
    /// To begin or end a download.
    Download(DownloadAsk),
    /// To agree to a question that was not whole in sight.
    NotInSight,
    /// To open the profile file.
    Edit,
    /// To open the named API keys in Settings.
    ManageKeys,
    /// To open the named-key form for this provider and return to the picker.
    AddAccount(&'static str),
}

/// What typing a model's name after the command comes to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Named {
    /// One model alone has that name, or that in its name.
    One(Box<Picked>),
    /// None or several have, or the one has a question first, and this page shows it.
    Page(Box<ModelPage>),
}

impl ModelPage {
    /// The page for a session that goes by the profile `now`, on the row of its model.
    pub(crate) fn new(now: Profile, choices: ModelChoices) -> ModelPage {
        ModelPage::of(PicksFor::Session(now), choices)
    }

    /// The page before the first session, whose model becomes that of new sessions.
    /// A model that the user is asked about each time can't be that one.
    pub(crate) fn before_the_first_session(mut choices: ModelChoices) -> ModelPage {
        rule_out_those_asked_about_each_time(&mut choices, WhyNot::AskedEachTime);
        ModelPage::of(PicksFor::FirstSession, choices)
    }

    /// The page where the user picks the advisor. The one of now comes first. The session's own
    /// model is only in the list of its provider, since a stronger one is wanted.
    ///
    /// Halter runs one model at a time, so those that it runs itself are left out. A model that the
    /// user is asked about each time can't advise, since the advisor is asked without a question.
    pub(crate) fn for_the_advisor(
        mut choices: ModelChoices,
        beside: BesideTheAdvisor,
    ) -> ModelPage {
        choices.downloads = None;
        let is_it = |choice: &ModelChoice, model: &Option<ModelSettings>| {
            let model = model.as_ref();
            model.is_some_and(|model| is_one_model(&choice.profile.model, model))
        };
        let runs_it = |choice: &ModelChoice| choice.profile.model.provider == Provider::Local;
        let mut all = choices.all().into_iter();
        let now = all.find(|choice| is_it(choice, &beside.advisor) && !runs_it(choice));
        let now = now.cloned();
        choices.used.retain(|choice| {
            !runs_it(choice) && !is_it(choice, &beside.session) && !is_it(choice, &beside.advisor)
        });
        if let (Some(mut now), Some(advisor)) = (now, &beside.advisor) {
            let model = &mut now.profile.model;
            model.effort = advisor.effort;
            // A key goes nowhere but to the address it was named for.
            if crate::stored_keys::address(model) == crate::stored_keys::address(advisor) {
                model.key.clone_from(&advisor.key);
                model.api_key_env.clone_from(&advisor.api_key_env);
                now.inherits_key = false;
            }
            choices.used.insert(0, now);
        }
        rule_out_those_asked_about_each_time(&mut choices, WhyNot::NoAdvisor);
        ModelPage::of(PicksFor::Advisor(beside), choices)
    }

    /// Whether the user picks the advisor here.
    pub(crate) fn is_for_the_advisor(&self) -> bool {
        matches!(self.picks_for, PicksFor::Advisor(_))
    }

    /// The profile that the session goes by, on the page for its model.
    fn now(&self) -> Option<&Profile> {
        match &self.picks_for {
            PicksFor::Session(now) => Some(now),
            PicksFor::FirstSession | PicksFor::Advisor(_) => None,
        }
    }

    fn of(picks_for: PicksFor, choices: ModelChoices) -> ModelPage {
        ModelPage {
            picks_for,
            choices,
            chosen: 0,
            search: None,
            add_key: None,
            account: None,
            get_model: None,
            loading: None,
            lacks_a_model: false,
            question: None,
            held: None,
        }
    }

    /// The model that `name` stands for, or the page with a search for it.
    pub(crate) fn named(mut self, name: &str) -> Named {
        let all = self.choices.all();
        let exact: Vec<_> = all
            .iter()
            .filter(|choice| choice.profile.model.id == name)
            .collect();
        let part: Vec<_> = all.iter().filter(|choice| has(choice, name)).collect();
        if let ([one], _) | (_, [one]) = (&exact[..], &part[..]) {
            let one: ModelChoice = (**one).clone();
            match self.use_choice(&one, self.by_return(), false) {
                Asked::Use(picked) => return Named::One(picked),
                _ if self.is_in_use() => return Named::Page(Box::new(self)),
                _ => {}
            }
        }
        self.search_all();
        if let Some(search) = &mut self.search {
            name.clone_into(&mut search.typed);
            search.look();
        }
        Named::Page(Box::new(self))
    }

    /// Whether a question about a model is shown.
    pub(crate) fn asks_first(&self) -> bool {
        self.question.is_some()
    }

    /// The names of the models that the search shows.
    pub(crate) fn found(&self) -> Vec<&str> {
        let search = self.search.iter();
        let found = search.flat_map(|search| search.found.iter().map(|at| &search.models[*at]));
        found.map(|model| model.profile.model.id.as_str()).collect()
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        let was_in_use = self.is_in_use();
        let asked = self.key_taken(code);
        if asked == Asked::Nothing && self.lacks_a_model && was_in_use && !self.is_in_use() {
            return Asked::FindAgain;
        }
        asked
    }

    fn key_taken(&mut self, code: KeyCode) -> Asked {
        if self.account.is_some() {
            return self.key_in_account(code);
        }
        if let Some(question) = &self.question {
            return match code {
                KeyCode::Char('y' | 'Y') => question.yes(),
                KeyCode::Esc => {
                    self.question = None;
                    Asked::Nothing
                }
                _ => Asked::Nothing,
            };
        }
        if let Some(add_key) = &mut self.add_key {
            let asked = add_key.take_key(code);
            if asked == Asked::Close {
                self.add_key = None;
                return Asked::Nothing;
            }
            return asked;
        }
        let around = around(&self.choices, self.loading.as_ref());
        if let (Some(get_model), Some(around)) = (&mut self.get_model, around) {
            let asked = get_model.take_key(code, around);
            if asked == Asked::Close {
                self.get_model = None;
                return Asked::Nothing;
            }
            return asked;
        }
        if self.search.is_some() {
            return self.key_in_search(code);
        }
        let rows = self.first_way() + self.ways().len();
        match code {
            KeyCode::Esc | KeyCode::Char('q') => return Asked::Close,
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => self.chosen = (self.chosen + 1).min(rows.saturating_sub(1)),
            KeyCode::Left => self.step_effort(-1),
            KeyCode::Right => self.step_effort(1),
            KeyCode::Char('/') => self.search_all(),
            KeyCode::Char('r') => return Asked::FindAgain,
            KeyCode::Char('e') if self.saves() => return Asked::Edit,
            KeyCode::Char('k') if self.manages_keys() => return Asked::ManageKeys,
            KeyCode::Char('s') if self.saves() => return self.use_chosen(PickedFor::ThisSession),
            KeyCode::Char('a') if self.can_choose_account() => return self.choose_account(),
            KeyCode::Enter if self.on().is_some() => {
                return self.use_chosen(self.by_return());
            }
            KeyCode::Enter => self.open_chosen(),
            _ => {}
        }
        Asked::Nothing
    }

    /// Whether there is anything to choose.
    fn has_rows(&self) -> bool {
        let choices = &self.choices;
        !(self.ways().is_empty() && choices.used.is_empty() && choices.providers.is_empty())
    }

    fn manages_keys(&self) -> bool {
        self.now().is_some() && self.choices.may_manage_keys
    }

    fn can_add_a_key(&self) -> bool {
        !self.choices.keys_to_add.providers.is_empty()
    }

    /// The rows at the end, each a way to a model that isn't in the lists.
    fn ways(&self) -> Vec<Way> {
        let download = self.choices.downloads.as_ref().map(|_| Way::Download);
        let add_key = self.can_add_a_key().then_some(Way::AddKey);
        download.into_iter().chain(add_key).collect()
    }

    /// The place of the first of those rows.
    fn first_way(&self) -> usize {
        self.choices.used.len() + self.choices.providers.len()
    }

    /// The way to another model that the user is on.
    fn on_way(&self) -> Option<Way> {
        let index = self.chosen.checked_sub(self.first_way())?;
        self.ways().get(index).copied()
    }

    /// Whether the page waits for an answer of Hugging Face.
    pub(crate) fn waits_for_the_hub(&self) -> bool {
        self.get_model.as_ref().is_some_and(GetModel::waits)
    }

    /// Takes in the answer to an `Asked::Hub`.
    pub(crate) fn take_hub_answer(&mut self, answer: HubAnswer) {
        if let Some(get_model) = &mut self.get_model {
            get_model.take_answer(answer);
        }
    }

    /// Takes in how far the download is that runs, if one does.
    pub(crate) fn set_loading(&mut self, loading: Option<Loading>) {
        self.loading = loading;
    }

    /// What is known of downloads to this machine, when Halter runs models on it.
    pub(crate) fn downloads(&self) -> Option<&DownloadsHere> {
        self.choices.downloads.as_ref()
    }

    /// Says on the page of downloads why one did not begin or go on. Returns the words when that page
    /// is not shown, or has no room for them.
    pub(crate) fn say_of_the_download(&mut self, why: String) -> Option<String> {
        match &mut self.get_model {
            Some(get_model) => get_model.say(why),
            None => Some(why),
        }
    }

    /// Takes in what is known of downloads now.
    pub(crate) fn set_downloads(&mut self, downloads: DownloadsHere) {
        self.choices.downloads = Some(downloads);
    }

    /// The row that the user is on.
    pub(crate) fn place(&self) -> Place {
        match self.choices.used.get(self.chosen) {
            Some(choice) => Place::Model(choice.profile.model.clone()),
            None => Place::Below(self.chosen - self.choices.used.len()),
        }
    }

    /// Puts the user back on the row they were on before the page was made anew, so that a key they
    /// are about to press does what they expect.
    pub(crate) fn go_back_to(&mut self, place: &Place) {
        match place {
            Place::Model(model) => {
                let mut used = self.choices.used.iter_mut();
                let at = used.position(|it| is_one_model(&it.profile.model, model));
                self.chosen = at.unwrap_or_default();
                if let Some(choice) = at.and_then(|at| self.choices.used.get_mut(at)) {
                    choice.profile.model.effort = model.effort;
                }
            }
            Place::Below(rows) => self.chosen = self.choices.used.len() + rows,
        }
    }

    /// Notes that a model came which the lists lack. Returns whether the page can be made anew at
    /// once. Where that would lose what the user does, the page asks for it later.
    pub(crate) fn a_model_came(&mut self) -> bool {
        self.lacks_a_model = true;
        !self.is_in_use()
    }

    /// Whether the user is in the middle of something that a page made anew would lose.
    fn is_in_use(&self) -> bool {
        let get_model = self.get_model.as_ref();
        self.add_key.is_some()
            || self.question.is_some()
            || self.account.is_some()
            || self.search.is_some()
            || get_model.is_some_and(|get_model| !get_model.is_at_the_start())
    }

    /// Whether a key is being tested, which the page waits for.
    pub(crate) fn is_testing_a_key(&self) -> bool {
        self.add_key.as_ref().is_some_and(AddKey::is_testing)
    }

    /// Says why the key that was tested is not saved.
    pub(crate) fn key_not_saved(&mut self, why: String) {
        if let Some(add_key) = &mut self.add_key {
            add_key.not_saved(why);
        }
    }

    /// Whether the user can choose between this session alone and new ones too.
    fn saves(&self) -> bool {
        self.now().is_some() && matches!(self.choices.of_new_sessions, OfNewSessions::Saved(_))
    }

    /// Where a model that is picked with the return key counts.
    fn by_return(&self) -> PickedFor {
        if self.saves() || self.now().is_none() {
            PickedFor::NewSessionsToo
        } else {
            PickedFor::ThisSession
        }
    }

    fn key_in_search(&mut self, code: KeyCode) -> Asked {
        let saves = self.saves();
        let has_accounts = self.can_choose_account();
        let Some(search) = &mut self.search else {
            return Asked::Nothing;
        };
        let last = search.found.len().saturating_sub(1);
        match code {
            KeyCode::Esc if search.typed.is_empty() => self.search = None,
            KeyCode::Esc => {
                search.typed.clear();
                search.in_list = false;
                search.look();
            }
            KeyCode::Up | KeyCode::Down => {
                search.chosen = match code {
                    KeyCode::Up => search.chosen.saturating_sub(1),
                    _ => (search.chosen + 1).min(last),
                };
                search.in_list = true;
            }
            KeyCode::Char('s') if search.in_list && saves => {
                return self.use_chosen(PickedFor::ThisSession);
            }
            KeyCode::Char('a') if search.in_list && has_accounts => return self.choose_account(),
            KeyCode::Left => self.step_effort(-1),
            KeyCode::Right => self.step_effort(1),
            KeyCode::Backspace => {
                search.typed.pop();
                search.in_list = false;
                search.look();
            }
            KeyCode::Char(letter) => {
                search.typed.push(letter);
                search.in_list = false;
                search.look();
            }
            KeyCode::Enter => return self.use_chosen(self.by_return()),
            _ => {}
        }
        Asked::Nothing
    }

    /// Goes on with the model the user is on, which `counts` there, or asks first where they have
    /// to agree.
    fn use_chosen(&mut self, counts: PickedFor) -> Asked {
        let Some(choice) = self
            .on()
            .filter(|choice| choice.cannot().is_none())
            .cloned()
        else {
            return Asked::Nothing;
        };
        self.use_choice(&choice, counts, false)
    }

    fn key_in_account(&mut self, code: KeyCode) -> Asked {
        let can_use_here = self.now().is_some();
        let Some(page) = &mut self.account else {
            return Asked::Nothing;
        };
        match code {
            KeyCode::Esc => self.account = None,
            KeyCode::Up => page.chosen = page.chosen.saturating_sub(1),
            KeyCode::Down => {
                page.chosen = (page.chosen + 1).min(page.rows().len().saturating_sub(1));
            }
            KeyCode::Enter | KeyCode::Char('s') if code == KeyCode::Enter || can_use_here => {
                let (key, variable) = match page.rows().get(page.chosen) {
                    Some(KeyRow::Saved(name)) => (Some((*name).to_owned()), None),
                    Some(KeyRow::Variable(name)) => (None, Some((*name).to_owned())),
                    Some(KeyRow::Add(provider)) if code == KeyCode::Enter => {
                        return Asked::AddAccount(provider);
                    }
                    Some(KeyRow::Add(_)) | None => return Asked::Nothing,
                };
                let mut choice = (*page.choice).clone();
                choice.profile.model.key = key;
                choice.profile.model.api_key_env = variable;
                let counts = if code == KeyCode::Enter {
                    page.counts
                } else {
                    PickedFor::ThisSession
                };
                self.account = None;
                return self.pick_choice(&choice, counts);
            }
            _ => {}
        }
        Asked::Nothing
    }

    fn account_choices(&self, model: &ModelSettings) -> &[String] {
        let Some(at) = crate::stored_keys::address(model) else {
            return &[];
        };
        self.choices
            .accounts
            .iter()
            .find_map(|(address, names)| (*address == at).then_some(names.as_slice()))
            .unwrap_or_default()
    }

    /// The environment variables that have a key for the address of `model`.
    fn key_variables(&self, model: &ModelSettings) -> Vec<&str> {
        let at = crate::stored_keys::address(model);
        let variables = self.choices.key_variables.iter();
        let here = variables.filter(|(address, _)| Some(address) == at.as_ref());
        here.map(|(_, name)| name.as_str()).collect()
    }

    /// Whether the user can choose a key for `choice`. Variables alone are a choice only for a model
    /// that goes by a saved key. One whose own variable has no key fails and says so.
    fn has_another_key(&self, choice: &ModelChoice) -> bool {
        let model = &choice.profile.model;
        !self.account_choices(model).is_empty()
            || self.provider_to_add(model).is_some()
            || (self.selector_for(choice).key.is_some() && !self.key_variables(model).is_empty())
    }

    fn provider_to_add(&self, model: &ModelSettings) -> Option<&'static str> {
        if !self.manages_keys() || self.choices.only_local.is_on() {
            return None;
        }
        key_provider(model)
    }

    fn can_choose_account(&self) -> bool {
        self.on()
            .is_some_and(|choice| choice.cannot().is_none() && self.has_another_key(choice))
    }

    fn choose_account(&mut self) -> Asked {
        let Some(choice) = self.on().cloned() else {
            return Asked::Nothing;
        };
        self.use_choice(&choice, self.by_return(), true)
    }

    /// The selector for a catalog row, only inherited from the same endpoint. Rows from
    /// explicit profiles keep their own selectors, even at that same endpoint.
    fn selector_for<'a>(&'a self, choice: &'a ModelChoice) -> &'a ModelSettings {
        let model = &choice.profile.model;
        let Some(address) = crate::stored_keys::address(model).filter(|_| choice.inherits_key)
        else {
            return model;
        };
        let matches = |other: &&ModelSettings| {
            crate::stored_keys::address(other).as_ref() == Some(&address)
                && (other.key.is_some() || other.api_key_env.is_some())
        };
        let current = match &self.picks_for {
            PicksFor::Session(now) => Some(&now.model).filter(matches),
            PicksFor::FirstSession => None,
            PicksFor::Advisor(beside) => {
                let advisor = beside.advisor.as_ref().filter(matches);
                advisor.or(beside.session.as_ref().filter(matches))
            }
        };
        let saved = match &self.choices.of_new_sessions {
            OfNewSessions::Saved(Some(saved)) => Some(saved).filter(matches),
            _ => None,
        };
        current.or(saved).unwrap_or(model)
    }

    /// Whether a model has a known credential without choosing another one.
    fn known_key(&self, model: &ModelSettings, from_catalog: bool) -> bool {
        if model.key.is_none() && crate::stored_keys::variable_with_key(model).is_some() {
            return true;
        }
        let accounts = self.account_choices(model);
        if model.key.is_none() && model.api_key_env.is_none() {
            return !from_catalog && model.provider != Provider::Anthropic;
        }
        crate::stored_keys::saved_label(model)
            .is_some_and(|name| accounts.iter().any(|saved| saved == name))
    }

    fn use_choice(&mut self, choice: &ModelChoice, counts: PickedFor, ask_account: bool) -> Asked {
        let mut choice = choice.clone();
        let model = &choice.profile.model;
        let source = self.selector_for(&choice);
        let accounts = self.account_choices(model);
        let add = self.provider_to_add(model);
        let variables = self.key_variables(model);
        if self.has_another_key(&choice)
            && (ask_account || !self.known_key(source, choice.inherits_key))
        {
            let variables: Vec<String> = variables.into_iter().map(str::to_owned).collect();
            let by_variable = variables.iter().position(|name| goes_by(source, name));
            let by_saved = || {
                let selected = crate::stored_keys::saved_label(source)?;
                accounts.iter().position(|name| name == selected)
            };
            let chosen = by_variable
                .map(|at| accounts.len() + at)
                .or_else(by_saved)
                .unwrap_or_default();
            let counts = choice.picked(counts).counts;
            self.account = Some(AccountPick {
                choice: Box::new(choice),
                counts,
                accounts: accounts.to_vec(),
                variables,
                chosen,
                add,
            });
            return Asked::Nothing;
        }
        if source.key.is_some() && !self.known_key(source, choice.inherits_key) {
            return Asked::Nothing;
        }
        let key = source.key.clone();
        let variable = source.api_key_env.clone();
        choice.profile.model.key = key;
        choice.profile.model.api_key_env = variable;
        self.pick_choice(&choice, counts)
    }

    fn pick_choice(&mut self, choice: &ModelChoice, counts: PickedFor) -> Asked {
        self.question = Question::about(choice, &self.picks_for, counts);
        if self.question.is_some() {
            Asked::Nothing
        } else {
            Asked::Use(Box::new(choice.picked(counts)))
        }
    }

    /// Shows a just-saved account in the same picker without switching to it.
    pub(crate) fn account_added(&mut self, name: &str) {
        let Some(picker) = &mut self.account else {
            return;
        };
        let Some(address) = crate::stored_keys::address(&picker.choice.profile.model) else {
            return;
        };
        if !picker.accounts.iter().any(|saved| saved == name) {
            picker.accounts.push(name.to_owned());
            picker.accounts.sort();
        }
        picker.chosen = picker
            .accounts
            .iter()
            .position(|saved| saved == name)
            .unwrap_or_default();
        if let Some((_, names)) = self
            .choices
            .accounts
            .iter_mut()
            .find(|(at, _)| *at == address)
        {
            names.clone_from(&picker.accounts);
        } else {
            self.choices
                .accounts
                .push((address, picker.accounts.clone()));
        }
    }

    /// Notes that the page is drawn at `now`, and whether all that counts was in sight.
    pub(crate) fn drawn_at(&mut self, now: Timestamp, whole_in_sight: bool) {
        if let Some(question) = &mut self.question {
            question.drawn_at(now, whole_in_sight);
        }
        if let Some(get_model) = &mut self.get_model {
            get_model.drawn_at(now, whole_in_sight);
        }
    }

    /// Whether the page takes a key pressed at `now`: the yes to a question, and to a download, waits
    /// until what it is about has been in sight a moment.
    pub(crate) fn takes_key_at(&self, code: KeyCode, now: Timestamp) -> bool {
        if let Some(question) = &self.question {
            return question.takes_key_at(code, now);
        }
        let get_model = self.get_model.as_ref();
        get_model.is_none_or(|get_model| get_model.takes_key_at(code, now))
    }

    /// Takes a pasted key, or pasted text into a search. A model's name is one line.
    pub(crate) fn take_paste(&mut self, text: &str) {
        if self.account.is_some() {
            return;
        }
        if let Some(add_key) = &mut self.add_key {
            add_key.take_paste(text);
        } else if let Some(get_model) = &mut self.get_model {
            get_model.take_paste(text);
        } else if let Some(search) = &mut self.search {
            search
                .typed
                .push_str(text.lines().next().unwrap_or("").trim());
            search.look();
            search.in_list = false;
        }
    }

    /// The model the user is on, or none on a provider or where nothing matches.
    fn on(&self) -> Option<&ModelChoice> {
        match &self.search {
            Some(search) => search.models.get(*search.found.get(search.chosen)?),
            None => self.choices.used.get(self.chosen),
        }
    }

    fn step_effort(&mut self, steps: isize) {
        let on = match &mut self.search {
            Some(search) => search
                .found
                .get(search.chosen)
                .and_then(|index| search.models.get_mut(*index)),
            None => self.choices.used.get_mut(self.chosen),
        };
        if let Some(choice) = on {
            choice.step_effort(steps);
        }
    }

    fn search_all(&mut self) {
        let models = self.choices.all().into_iter().cloned().collect();
        self.search = Some(Search::new("All models".to_owned(), Of::All, models));
    }

    /// Goes to the models of the provider called `name`, when it is on the page.
    pub(crate) fn open_provider(&mut self, name: &str) {
        let mut providers = self.choices.providers.iter();
        if let Some(index) = providers.position(|provider| provider.name == name) {
            self.chosen = self.choices.used.len() + index;
            self.open_chosen();
        }
    }

    fn open_chosen(&mut self) {
        match self.on_way() {
            Some(Way::AddKey) => {
                let keys = &self.choices.keys_to_add;
                self.add_key = Some(AddKey::new(keys.providers.clone(), keys.place));
                return;
            }
            Some(Way::Download) => {
                self.get_model = Some(GetModel::default());
                return;
            }
            None => {}
        }
        let index = self.chosen.checked_sub(self.choices.used.len());
        if let Some(provider) = index.and_then(|index| self.choices.providers.get(index)) {
            let (title, of) = if provider.key == KeyPlace::NotNeeded {
                (format!("Models in {}", provider.name), Of::Server)
            } else {
                (format!("Models from {}", provider.name), Of::Provider)
            };
            self.search = Some(Search::new(title, of, provider.models.clone()));
        }
    }

    /// The keys that act on the page now, each with what it does, in fewer words where the window
    /// is `narrow`.
    pub(crate) fn keys(&self, send: &str, narrow: bool) -> Vec<KeyHint> {
        if let Some(account) = &self.account {
            let mut keys = vec![KeyHint::new("↑ ↓", "choose a key")];
            if matches!(account.rows().get(account.chosen), Some(KeyRow::Add(_))) {
                keys.push(KeyHint::new(send, "add a key"));
            } else if account.counts == PickedFor::NewSessionsToo && self.now().is_some() {
                let scope = if narrow {
                    "use here + new sessions"
                } else {
                    "use here and in new sessions"
                };
                keys.push(KeyHint::new(send, scope));
                keys.push(KeyHint::new("s", "use here only"));
            } else {
                let scope = match &self.picks_for {
                    PicksFor::Session(_) => "use in this session only",
                    PicksFor::FirstSession => "start with this key",
                    PicksFor::Advisor(_) => "use this key for the advisor",
                };
                keys.push(KeyHint::new(send, scope));
            }
            return keys;
        }
        if self.question.is_some() {
            return vec![KeyHint::new("y", "send it there")];
        }
        if let Some(add_key) = &self.add_key {
            return add_key.keys(send, narrow);
        }
        if let (Some(get_model), Some(around)) = (&self.get_model, self.around()) {
            return get_model.keys(send, narrow, around);
        }
        let mut keys = Vec::new();
        let on = self.on();
        if on.is_some_and(|choice| choice.cannot().is_none()) {
            let uses = match (&self.picks_for, self.saves(), narrow) {
                (PicksFor::FirstSession, ..) => "start with this model",
                (PicksFor::Advisor(_), ..) => "make it the advisor",
                (PicksFor::Session(_), true, false) => "use this model, here and in new sessions",
                (PicksFor::Session(_), true, true) => "use it",
                (PicksFor::Session(_), false, false) => "use this model in this session",
                (PicksFor::Session(_), false, true) => "use this model",
            };
            if let Some(choice) = on {
                let model = self.selector_for(choice);
                let known = self.known_key(model, choice.inherits_key);
                if self.can_choose_account() && !known {
                    keys.push(KeyHint::new(send, "choose a key"));
                } else if model.key.is_none() || known {
                    keys.push(KeyHint::new(send, uses));
                    keys.extend(self.key_for_this_session(narrow));
                }
            }
            if self.can_choose_account() && self.search.as_ref().is_none_or(|search| search.in_list)
            {
                keys.push(KeyHint::new("a", "change API key"));
            }
        } else if on.is_none() && self.search.is_none() && self.has_rows() {
            let opens = match self.on_way() {
                Some(Way::AddKey) => "choose a provider",
                Some(Way::Download) => "see what to download",
                None => "see its models",
            };
            keys.push(KeyHint::new(send, opens));
        }
        if on.is_some_and(|choice| !choice.efforts.is_empty()) {
            let changes = if narrow {
                "effort"
            } else {
                "change the reasoning effort"
            };
            keys.push(KeyHint::new("← →", changes));
        }
        if self.search.is_none() {
            let searches = if narrow {
                "search all"
            } else {
                "search all models"
            };
            keys.push(KeyHint::new("/", searches));
            if self.manages_keys() {
                keys.push(KeyHint::new("k", "manage API keys"));
            }
            if self.saves() {
                let opens = if narrow {
                    "open profile"
                } else {
                    "open profile.toml, where this is saved"
                };
                keys.push(KeyHint::new("e", opens));
            }
        }
        keys
    }

    /// The key that uses a model in this session alone, or the way to it from a search.
    fn key_for_this_session(&self, narrow: bool) -> Option<KeyHint> {
        if !self.saves() {
            return None;
        }
        let typing = self.search.as_ref().is_some_and(|search| !search.in_list);
        Some(match (typing, narrow) {
            (false, false) => KeyHint::new("s", "use it in this session only"),
            (false, true) => KeyHint::new("s", "in this session"),
            (true, false) => KeyHint::new(
                "↓",
                "go to the list, where s uses a model in this session only",
            ),
            (true, true) => KeyHint::new("↓", "go to the list"),
        })
    }

    /// What the escape key does.
    pub(crate) fn escape(&self) -> &'static str {
        if self.question.is_some() || self.account.is_some() {
            return "go back";
        }
        if let Some(add_key) = &self.add_key {
            return add_key.escape();
        }
        if let Some(get_model) = &self.get_model {
            return get_model.escape();
        }
        match &self.search {
            Some(search) if !search.typed.is_empty() => "clear the search",
            Some(_) => "go back",
            None => match &self.picks_for {
                PicksFor::Session(_) => "close",
                PicksFor::FirstSession => "leave Halter",
                PicksFor::Advisor(_) => "go back",
            },
        }
    }

    /// The page's lines at `now` for a window `width` columns wide, which of them are the chosen
    /// row's, and how many stand above the first row.
    pub(crate) fn lines(
        &self,
        now: Timestamp,
        time_zone: &TimeZone,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Range<usize>, usize) {
        let mut page = Drawn {
            lines: Vec::new(),
            chosen: 0..0,
            width,
            theme,
        };
        if let Some(account) = &self.account {
            page.title("Choose an API key");
            let model = &account.choice.profile.model;
            page.sentence(&format!(
                "For {} on {}.",
                plain(&model.id),
                plain(&account.choice.runs_on)
            ));
            page.gap(1);
            let source = self.selector_for(&account.choice);
            let by_variable = account.variables.iter().any(|name| goes_by(source, name));
            let selected = crate::stored_keys::saved_label(source).filter(|_| !by_variable);
            let label = |row: &KeyRow| match row {
                KeyRow::Saved(name) if selected == Some(name) => format!("{name} (model key)"),
                KeyRow::Saved(name) => (*name).to_owned(),
                KeyRow::Variable(name) if goes_by(source, name) => {
                    format!("{} (environment, model key)", plain(name))
                }
                KeyRow::Variable(name) => format!("{} (environment)", plain(name)),
                KeyRow::Add(_) => "Add an API key".to_owned(),
            };
            let rows: Vec<_> = account
                .rows()
                .iter()
                .map(|row| vec![(label(row), theme.text)])
                .collect();
            page.table(&[column("API key", 0)], &rows, Some(account.chosen));
            let heading = page.chosen.start.saturating_sub(account.chosen);
            return (page.lines, page.chosen, heading);
        }
        if let Some(question) = &self.question {
            question.draw(&mut page);
            return (page.lines, page.chosen, 0);
        }
        if let Some(add_key) = &self.add_key {
            add_key.draw(&mut page);
            return (page.lines, page.chosen, 0);
        }
        if let (Some(get_model), Some(around)) = (&self.get_model, self.around()) {
            get_model.draw(&mut page, around);
            let heading = page.chosen.start;
            return (page.lines, page.chosen, heading);
        }
        match &self.search {
            Some(search) => search.draw(self, &mut page),
            None => self.draw_list(now, time_zone, &mut page),
        }
        let heading = match &self.search {
            Some(search) => page.chosen.start.saturating_sub(search.chosen),
            None if self.chosen < self.choices.used.len() => {
                page.chosen.start.saturating_sub(self.chosen)
            }
            None => page.chosen.start,
        };
        (page.lines, page.chosen, heading)
    }

    fn key_words(&self, model: &ModelSettings, from_catalog: bool, can_choose: bool) -> String {
        let key = if !self.known_key(model, from_catalog) {
            return if can_choose {
                "Choose a key"
            } else {
                "Key unavailable"
            }
            .to_owned();
        } else if crate::stored_keys::variable_with_key(model).is_some() {
            "Configured key"
        } else if let Some(name) = crate::stored_keys::saved_label(model) {
            name
        } else {
            return "No key needed".to_owned();
        };
        let key = plain(key);
        key_provider(model).map_or_else(|| key.clone(), |provider| format!("{provider} / {key}"))
    }

    /// The model and key used here and those used by new sessions.
    fn draw_selection(&self, page: &mut Drawn) {
        if let PicksFor::Advisor(beside) = &self.picks_for {
            let named = [
                ("This session", &beside.session),
                ("Advisor", &beside.advisor),
            ];
            for (whose, model) in named {
                if let Some(model) = model {
                    let effort = model.effort.map(|effort| format!(", {}", effort.name()));
                    page.sentence(&format!(
                        "{whose}: {}{}",
                        plain(&model.id),
                        effort.unwrap_or_default()
                    ));
                }
            }
        }
        if let Some(now) = self.now() {
            let now = &now.model;
            page.sentence(&format!(
                "This session: {} · {}",
                plain(&now.id),
                self.key_words(now, false, false)
            ));
            match &self.choices.of_new_sessions {
                OfNewSessions::Saved(Some(new)) => page.sentence(&format!(
                    "New sessions: {} · {}",
                    plain(&new.id),
                    self.key_words(new, false, false)
                )),
                OfNewSessions::Saved(None) => {}
                OfNewSessions::FromFlag(flag) => page.sentence(&format!(
                    "Changes are for this session only because Halter started with {flag}."
                )),
            }
        }
    }

    /// What the table has no room for, under the row of the highlighted model.
    fn draw_details(&self, page: &mut Drawn<'_>) {
        let Some(choice) = self.on().filter(|it| it.cannot().is_none()) else {
            return;
        };
        page.detail_for_choice(&self.key_of(choice));
        let Some(prices) = &choice.prices else {
            return;
        };
        for long in &prices.long_prompts {
            page.detail_for_choice(&format!(
                "Prompts over {} tokens: {} input, {} output",
                token_count(long.over_tokens),
                price_words(long.input),
                price_words(long.output)
            ));
        }
        for line in peak_words(&prices.peak_hours) {
            page.detail_for_choice(&line);
        }
    }

    fn key_of(&self, choice: &ModelChoice) -> String {
        let can_choose = self.can_choose_account();
        let key = self.key_words(self.selector_for(choice), choice.inherits_key, can_choose);
        let action = if can_choose && self.search.as_ref().is_some_and(|search| !search.in_list) {
            " (↓ then a to change)"
        } else {
            ""
        };
        format!("API key: {key}{action}")
    }

    /// That only local models are allowed, and which file says so.
    fn only_local(&self) -> &'static str {
        if self.choices.only_local.by_project {
            "This project's policy file allows only local models, so hosted ones are hidden and web \
             search is off."
        } else {
            "Your policy file allows only local models, so hosted ones are hidden and web search is \
             off. /settings changes that."
        }
    }

    /// What there is to start with, and what to do when there is nothing.
    fn what_was_found(&self) -> String {
        if self.choices.only_local.is_on() {
            let found = if self.choices.all().is_empty() {
                "Halter found none that is ready. Start a model server, or load a model in it, \
                 and press r to look again."
            } else {
                "These are ready to use."
            };
            return format!("{} {found}", self.only_local());
        }
        let looked = "Halter looked for API keys and local model servers.";
        if !self.choices.all().is_empty() {
            return format!("{looked} These are ready to use.");
        }
        let found = if self.choices.providers.is_empty() {
            "It found none."
        } else {
            "It found no model that can be used yet, and a server's list says why."
        };
        if self.can_add_a_key() {
            format!(
                "{looked} {found} Add an API key, or start a model server and press r to look again."
            )
        } else {
            format!(
                "{looked} {found} Set an environment variable such as OPENAI_API_KEY and start \
                 Halter again, or start a model server and press r to look again."
            )
        }
    }

    fn draw_list(&self, now: Timestamp, time_zone: &TimeZone, page: &mut Drawn) {
        let theme = page.theme;
        page.title(match &self.picks_for {
            PicksFor::Session(_) => "Choose a model",
            PicksFor::FirstSession => "Choose a model to start with",
            PicksFor::Advisor(_) => "Choose the advisor's model",
        });
        self.draw_selection(page);
        match &self.picks_for {
            PicksFor::Session(_) => {}
            PicksFor::FirstSession => page.sentence(&self.what_was_found()),
            PicksFor::Advisor(_) => {
                page.sentence(WHAT_THE_ADVISOR_IS);
                if self.choices.only_local.is_on() || self.choices.all().is_empty() {
                    page.sentence(&self.what_was_found());
                }
            }
        }
        if let Some(held) = &self.held {
            page.sentence(held);
        }
        if self.now().is_some() && self.choices.only_local.is_on() {
            page.sentence(self.only_local());
        }
        if self.on().zip(self.now()).is_some_and(|(choice, now)| {
            is_one_model(&choice.profile.model, &now.model)
                && choice.profile.model.effort != now.model.effort
        }) {
            page.sentence(EFFORT_COSTS);
        }
        let on = self.on();
        if let Some((choice, here)) = on.and_then(|on| Some((on, on.on_this_machine.as_ref()?)))
            && choice.cannot().is_some()
        {
            page.gap(1);
            page.sentence(&local_list::says(choice, here)[0]);
        }
        if let Some(says) = on.and_then(tested_words) {
            page.gap(1);
            page.sentence(&says);
        }
        let rows: Vec<Vec<Value>> = self
            .choices
            .used
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let mut row = model_row(choice, index == self.chosen, theme);
                row.push(last_used(choice.last_used, now, time_zone, theme));
                row
            })
            .collect();
        let columns = [
            MODEL,
            RUNS_ON,
            EFFORT,
            INPUT,
            OUTPUT,
            CONTEXT,
            column("Last used", 5),
        ];
        if !rows.is_empty() {
            page.gap(1);
            page.table(&columns, &rows, Some(self.chosen));
            self.draw_details(page);
        }
        if !self.choices.providers.is_empty() {
            page.gap(if rows.is_empty() { 1 } else { 2 });
            let rows: Vec<Vec<Value>> = self
                .choices
                .providers
                .iter()
                .map(|provider| provider_row(provider, theme))
                .collect();
            let columns = [column("Provider", 0), column("Models", 1)];
            let chosen = self.chosen.checked_sub(self.choices.used.len());
            page.table(&columns, &rows, chosen);
        }
        let ways: Vec<_> = self
            .ways()
            .into_iter()
            .map(|way| self.way_row(way, theme))
            .collect();
        if !ways.is_empty() {
            page.gap(2);
            page.title("Or add another");
            let laid = laid_out(&[column("", 0), column("", 1)], &ways, page.room(), theme);
            page.rows(laid.rows, self.chosen.checked_sub(self.first_way()));
        }
    }

    fn way_row(&self, way: Way, theme: &Theme) -> Vec<Value> {
        let (name, says) = match way {
            Way::Download => ("Download an open model", self.downloads_say()),
            Way::AddKey => (
                "Add an API key",
                add_key::words_for(&self.choices.keys_to_add.providers),
            ),
        };
        vec![(name.to_owned(), theme.text), (says, theme.quiet)]
    }

    /// The download that runs or waits to be gone on with, or else why to download a model.
    fn downloads_say(&self) -> String {
        let downloads = self.choices.downloads.as_ref();
        let unfinished = downloads.and_then(|it| it.unfinished.first());
        match (&self.loading, unfinished) {
            (Some(loading), _) => format!("{} is on its way.", loading.id),
            (None, Some((model, _))) => format!("{} is not finished.", model.id),
            (None, None) => format!(
                "It runs on {}, so your code stays here.",
                downloads.map_or("this machine", |it| it.called)
            ),
        }
    }

    fn around(&self) -> Option<Around<'_>> {
        around(&self.choices, self.loading.as_ref())
    }
}

/// A row that leads to a model that isn't in the lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Download,
    AddKey,
}

fn around<'a>(choices: &'a ModelChoices, loading: Option<&'a Loading>) -> Option<Around<'a>> {
    let here = choices.downloads.as_ref()?;
    Some(Around { here, loading })
}

impl Search {
    fn new(title: String, of: Of, models: Vec<ModelChoice>) -> Search {
        let mut search = Search {
            title,
            of,
            models,
            typed: String::new(),
            found: Vec::new(),
            chosen: 0,
            in_list: false,
        };
        search.look();
        search
    }

    /// Finds what matches the text typed so far.
    fn look(&mut self) {
        let models = self.models.iter().enumerate();
        self.found = models
            .filter(|(_, choice)| has(choice, &self.typed))
            .map(|(index, _)| index)
            .collect();
        self.chosen = 0;
    }

    fn draw(&self, models: &ModelPage, page: &mut Drawn) {
        let theme = page.theme;
        let on = self.found.get(self.chosen);
        let on = on.and_then(|index| self.models.get(*index));
        page.title(&self.title);
        models.draw_selection(page);
        let cursor = (!self.in_list).then(cursor);
        page.written(&self.typed, cursor, "Type part of a name");
        page.gap(1);
        let rows: Vec<Vec<Value>> = self
            .found
            .iter()
            .filter_map(|index| self.models.get(*index))
            .enumerate()
            .map(|(index, choice)| {
                if let (Of::Server, Some(here)) = (self.of, &choice.on_this_machine) {
                    return local_list::row(choice, here, theme);
                }
                let mut row = model_row(choice, index == self.chosen, theme);
                if self.of == Of::Provider {
                    row.remove(1);
                }
                row
            })
            .collect();
        let mut columns = match self.of {
            Of::Server => local_list::COLUMNS.to_vec(),
            Of::All | Of::Provider => vec![MODEL, RUNS_ON, EFFORT, INPUT, OUTPUT, CONTEXT],
        };
        if self.of == Of::Provider {
            columns.remove(1);
        }
        if !rows.is_empty() {
            page.table(&columns, &rows, Some(self.chosen));
            models.draw_details(page);
            page.gap(1);
        }
        let count = match rows.len() {
            0 => "No model matches.".to_owned(),
            1 => "1 model matches.".to_owned(),
            count => format!("{count} models match."),
        };
        match (
            self.of,
            on.and_then(|on| Some((on, on.on_this_machine.as_ref()?))),
        ) {
            (Of::Server, Some((on, here))) => {
                for (index, words) in local_list::says(on, here).iter().enumerate() {
                    page.gap(usize::from(index > 0));
                    page.sentence(words);
                }
                if on.cannot().is_some() {
                    // The reason is worth more than the other rows where there is little room.
                    page.chosen.end = page.lines.len();
                }
            }
            (Of::Server, None) => page.sentence(&count),
            (Of::All | Of::Provider, _) => page.sentence(&format!("{count} {HIDDEN}")),
        }
    }
}

/// Marks the models that the user is asked about each time as ones that can't be picked, since `why`.
fn rule_out_those_asked_about_each_time(choices: &mut ModelChoices, why: WhyNot) {
    let listed = choices.providers.iter_mut().flat_map(|it| &mut it.models);
    for choice in choices.used.iter_mut().chain(listed) {
        if let Some(here) = &mut choice.on_this_machine
            && here.asks == Asks::EachTime
        {
            here.cannot = here.cannot.or(Some(why));
        }
    }
}

/// Whether every word of `typed` is in the model's id or in the name of who serves it.
fn has(choice: &ModelChoice, typed: &str) -> bool {
    let name = format!("{} {}", choice.profile.model.id, choice.runs_on).to_lowercase();
    let typed = typed.to_lowercase();
    typed.split_whitespace().all(|word| name.contains(word))
}

const fn column(heading: &'static str, goes: u8) -> Column {
    Column {
        heading,
        above: "",
        goes,
    }
}

const MODEL: Column = column("Model", 0);
const RUNS_ON: Column = column("Runs on", 1);
const EFFORT: Column = column("Effort", 2);
const INPUT: Column = Column {
    above: "Price per 1M tokens",
    ..column("Input", 3)
};
const OUTPUT: Column = column("Output", 3);
const CONTEXT: Column = column("Context", 4);

/// Where the next letter goes.
fn cursor() -> Span<'static> {
    Span::styled(" ", Style::new().add_modifier(Modifier::REVERSED))
}

/// The values of a model: its name, who serves it, its effort, both prices and its context window.
fn model_row(choice: &ModelChoice, chosen: bool, theme: &Theme) -> Vec<Value> {
    let effort = match choice.profile.model.effort {
        Some(effort) if chosen && !choice.efforts.is_empty() => {
            (format!("‹ {} ›", effort.name()), theme.amber)
        }
        Some(effort) => (effort.name().to_owned(), theme.text),
        None if choice.efforts.is_empty() => (String::new(), theme.text),
        None => ("default".to_owned(), theme.quiet),
    };
    let price = |of: fn(&Prices) -> f64| match &choice.prices {
        Some(prices) => (price_words(of(prices)), theme.text),
        None => ("unknown".to_owned(), theme.quiet),
    };
    vec![
        (plain(&choice.profile.model.id), theme.text),
        (plain(&choice.runs_on), theme.text),
        effort,
        price(|prices| prices.input),
        price(|prices| prices.output),
        (
            choice.window_tokens.map_or_else(String::new, window_words),
            theme.text,
        ),
    ]
}

/// When a model costs more, in one line for all hours that share their days and their factor.
fn peak_words(peaks: &[PeakHours]) -> Vec<String> {
    let mut lines: Vec<(&PeakHours, Vec<String>)> = Vec::new();
    for peak in peaks {
        let hours = format!("{} to {}", peak.from, peak.to);
        let same = |(first, _): &&mut (&PeakHours, Vec<String>)| {
            first.days == peak.days && first.factor.total_cmp(&peak.factor).is_eq()
        };
        match lines.iter_mut().find(same) {
            Some((_, all)) => all.push(hours),
            None => lines.push((peak, vec![hours])),
        }
    }
    let line = |(first, hours): (&PeakHours, Vec<String>)| {
        let (factor, days) = (first.factor, day_words(&first.days));
        let hours = hours.join(" and ");
        format!("Peak hours: {factor}x these prices, {days} {hours} UTC")
    };
    lines.into_iter().map(line).collect()
}

/// Days as people name them: `Mon to Fri` for some in a row, and each by its name otherwise.
fn day_words(days: &[Day]) -> String {
    let name = |day: &Day| format!("{day:?}");
    let in_a_row = Day::ALL.windows(days.len().max(1)).any(|row| row == days);
    match days {
        [first, _, .., last] if in_a_row => format!("{} to {}", name(first), name(last)),
        _ => days.iter().map(name).collect::<Vec<_>>().join(", "),
    }
}

/// A context window as people name it. One that was set in steps of 1,024 tokens is counted in
/// those, so 65,536 is `64K`.
fn window_words(tokens: u64) -> String {
    let steps = tokens / 1_024;
    match (tokens % 1_024, tokens % 1_000) {
        (0, 1..) if steps.is_multiple_of(1_024) => format!("{}M", steps / 1_024),
        (0, 1..) => format!("{steps}K"),
        _ => token_count(tokens),
    }
}

/// A price in US dollars to the cent, or with as many decimals as a smaller one needs.
fn price_words(price: f64) -> String {
    if price == 0.0 {
        return "free".to_owned();
    }
    let exact = format!("{price:.4}");
    let cents = exact.len() - 2;
    let rest = exact[cents..].trim_end_matches('0');
    format!("${}{rest}", &exact[..cents])
}

/// A row of the page, however many models are listed.
pub(crate) enum Place {
    Model(ModelSettings),
    /// So many rows below the last model.
    Below(usize),
}

/// What the test of a model told that Halter runs itself, or none for any other model.
fn tested_words(choice: &ModelChoice) -> Option<String> {
    if choice.profile.model.provider != Provider::Local {
        return None;
    }
    let id = plain(&choice.profile.model.id);
    let Some(test) = choice.test else {
        return Some(format!(
            "Halter makes a test tool call with {id} before its first use."
        ));
    };
    if test.tool_calls == ToolCalls::Fail {
        return Some(format!("{id} can't be used: {NO_TOOL_CALLS}."));
    }
    test.speed.map(|speed| {
        format!(
            "{id} processes {} tokens/s of a prompt here and generates {} tokens/s.",
            speed.prompt_processing, speed.generation
        )
    })
}

fn last_used(
    last_used: Option<LastUsed>,
    now: Timestamp,
    time_zone: &TimeZone,
    theme: &Theme,
) -> Value {
    match last_used {
        Some(LastUsed::Now) => ("now".to_owned(), theme.green),
        Some(LastUsed::At(then)) => (day_of(then, now, time_zone), theme.text),
        None => ("never".to_owned(), theme.quiet),
    }
}

/// The catalog provider for a key at this exact origin.
/// Whether `model` gets its key from `variable`, which has one.
fn goes_by(model: &ModelSettings, variable: &str) -> bool {
    model.key.is_none() && model.api_key_env.as_deref() == Some(variable)
}

fn key_provider(model: &ModelSettings) -> Option<&'static str> {
    let address = crate::stored_keys::address(model)?;
    let owner = halter_core::key_store::KeyOwner::Address(address);
    halter_models::KNOWN_PROVIDERS
        .iter()
        .find(|provider| crate::key_test::owner_of(provider).as_ref() == Some(&owner))
        .map(|provider| provider.name)
}

fn provider_row(provider: &ProviderChoice, theme: &Theme) -> Vec<Value> {
    vec![
        (provider.name.clone(), theme.text),
        (provider.usable().count().to_string(), theme.text),
    ]
}

/// The lines of the page as they are drawn.
struct Drawn<'a> {
    lines: Vec<Line<'static>>,
    /// The lines of the chosen row.
    chosen: Range<usize>,
    width: usize,
    theme: &'a Theme,
}

impl<'a> Drawn<'a> {
    fn empty(width: usize, theme: &'a Theme) -> Drawn<'a> {
        Drawn {
            lines: Vec::new(),
            chosen: 0..0,
            width,
            theme,
        }
    }

    /// The rows as plain text, without the space at their start and end.
    fn text(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            let line = line.to_string();
            let start = line.len() - line.trim_start().len();
            text.push_str(line[start.min(TEXT_START)..].trim_end());
            text.push('\n');
        }
        text
    }

    fn room(&self) -> usize {
        self.width.saturating_sub(TEXT_START + MARGIN).max(1)
    }

    fn gap(&mut self, rows: usize) {
        self.lines.resize(self.lines.len() + rows, Line::default());
    }

    /// The page's title with an empty row under it.
    fn title(&mut self, words: &str) {
        self.bold(words);
        self.gap(1);
    }

    fn bold(&mut self, words: &str) {
        for row in wrap(words, self.room()) {
            self.lines.push(Line::from(vec![
                Span::raw(" ".repeat(TEXT_START)),
                Span::styled(row, Style::new().add_modifier(Modifier::BOLD)),
            ]));
        }
    }

    fn sentence(&mut self, words: &str) {
        let quiet = Style::new().fg(self.theme.quiet);
        for row in wrap(words, self.room()) {
            self.lines.push(Line::from(vec![
                Span::raw(" ".repeat(TEXT_START)),
                Span::styled(row, quiet),
            ]));
        }
    }

    /// The row where the user types, with a `hint` while nothing is typed.
    fn written(&mut self, typed: &str, cursor: Option<Span<'static>>, hint: &'static str) {
        let theme = self.theme;
        let mut spans = vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(marks::BAR, Style::new().fg(theme.green)),
            Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
        ];
        if typed.is_empty() {
            spans.push(cursor.unwrap_or_else(|| Span::raw(" ")));
            spans.push(Span::styled(hint, Style::new().fg(theme.faint)));
        } else {
            // The end is where the user types, so it is the start that has no room.
            let mut rows = pieces(&plain(typed), self.room() - 1);
            let shown = rows.pop().unwrap_or_default();
            spans.push(Span::styled(shown, Style::new().fg(theme.text)));
            spans.extend(cursor);
        }
        let line = filled(Line::from(spans), self.width);
        self.lines
            .push(line.style(Style::new().bg(theme.writing_fill)));
    }

    /// `rows` under the headings of `columns`, with the mark and the fill on the `chosen` one.
    fn table(&mut self, columns: &[Column], rows: &[Vec<Value>], chosen: Option<usize>) {
        let theme = self.theme;
        let laid = laid_out(columns, rows, self.room(), theme);
        let left = " ".repeat(TEXT_START);
        for heading in laid.headings {
            let mut spans = vec![Span::raw(left.clone())];
            spans.extend(heading);
            self.lines.push(Line::from(spans));
        }
        self.gap(1);
        self.rows(laid.rows, chosen);
    }

    /// Keeps the key under its model when the list scrolls in a short terminal.
    fn detail_for_choice(&mut self, words: &str) {
        let at = self.chosen.end;
        let start = self.lines.len();
        self.sentence(words);
        let detail = self.lines.split_off(start);
        self.chosen.end += detail.len();
        self.lines.splice(at..at, detail);
    }

    /// `rows` in groups, each under its title, with one row of headings above them all. A group
    /// without rows is left out.
    fn grouped(
        &mut self,
        columns: &[Column],
        rows: &[Vec<Value>],
        groups: &[(&'static str, Range<usize>)],
        chosen: usize,
    ) {
        let laid = laid_out(columns, rows, self.room(), self.theme);
        if rows.is_empty() {
            return;
        }
        for heading in laid.headings {
            let mut spans = vec![Span::raw(" ".repeat(TEXT_START))];
            spans.extend(heading);
            self.lines.push(Line::from(spans));
        }
        let mut is_first = true;
        for (title, group) in groups.iter().filter(|(_, group)| !group.is_empty()) {
            self.gap(if is_first { 1 } else { 2 });
            is_first = false;
            self.title(title);
            let rows = laid.rows[group.clone()].to_vec();
            let chosen = chosen.checked_sub(group.start);
            self.rows(rows, chosen.filter(|chosen| *chosen < group.len()));
        }
    }

    /// What `rows` say of one thing, each a name and a value that goes on below itself.
    fn named(&mut self, rows: Vec<(&'static str, Value)>) {
        let quiet = Style::new().fg(self.theme.quiet);
        let names = rows.iter().map(|(name, _)| display_width(name)).max();
        let names = names.unwrap_or(0) + 3;
        for (name, (value, colour)) in rows {
            let mut before = format!("{name:names$}");
            for row in wrap(&value, self.room().saturating_sub(names).max(1)) {
                self.lines.push(Line::from(vec![
                    Span::raw(" ".repeat(TEXT_START)),
                    Span::styled(before, quiet),
                    Span::styled(row, Style::new().fg(colour)),
                ]));
                before = " ".repeat(names);
            }
        }
    }

    /// `rows` with the mark and the fill on the `chosen` one.
    fn rows(&mut self, rows: Vec<Vec<Span<'static>>>, chosen: Option<usize>) {
        let theme = self.theme;
        for (index, row) in rows.into_iter().enumerate() {
            let is_chosen = chosen == Some(index);
            let mark = if is_chosen { marks::CHOSEN } else { " " };
            let mut spans = vec![
                Span::raw(" ".repeat(MARGIN)),
                Span::styled(mark, Style::new().fg(theme.amber)),
                Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
            ];
            spans.extend(row);
            let mut line = Line::from(spans);
            if is_chosen {
                self.chosen = self.lines.len()..self.lines.len() + 1;
                line = filled(line, self.width).style(Style::new().bg(theme.chosen_fill));
            }
            self.lines.push(line);
        }
    }
}

/// `line` with spaces up to the edge of the window, so that a fill reaches it.
fn filled(mut line: Line<'static>, width: usize) -> Line<'static> {
    let rest = width.saturating_sub(line.width());
    line.push_span(Span::raw(" ".repeat(rest)));
    line
}

#[cfg(test)]
mod tests {
    use halter_core::key_address::KeyAddress;
    use halter_core::model::Effort;
    use halter_core::model_list::{ModelSpeed, ModelTest};
    use halter_core::policy::OnlyLocal;
    use halter_core::profile::LongPromptPrices;
    use halter_models::KNOWN_PROVIDERS;

    use super::*;
    use crate::model_choices::tests::{
        made_up_choices, made_up_choices_with_keys_to_add, made_up_choices_with_servers,
    };
    use crate::open_models::tests::made_up_downloads;
    use crate::ui::theme::DARK;

    fn page() -> ModelPage {
        let choices = made_up_choices();
        ModelPage::new(choices.used[0].profile.clone(), choices)
    }

    fn session_model(picks_for: &mut PicksFor) -> &mut ModelSettings {
        match picks_for {
            PicksFor::Session(now) => &mut now.model,
            PicksFor::FirstSession | PicksFor::Advisor(_) => panic!("the page has a session"),
        }
    }

    fn press(page: &mut ModelPage, keys: &[KeyCode]) -> Asked {
        let mut asked = Asked::Nothing;
        for key in keys {
            asked = page.take_key(*key);
        }
        asked
    }

    fn write(page: &mut ModelPage, text: &str) {
        for letter in text.chars() {
            page.take_key(KeyCode::Char(letter));
        }
    }

    fn picked(asked: &Asked) -> Option<(&str, Option<Effort>)> {
        match asked {
            Asked::Use(picked) => Some((&picked.profile.model.id, picked.profile.model.effort)),
            Asked::Nothing
            | Asked::Edit
            | Asked::ManageKeys
            | Asked::Close
            | Asked::FindAgain
            | Asked::NotInSight
            | Asked::TestKey(..)
            | Asked::Hub(_)
            | Asked::AddAccount(_)
            | Asked::Download(_) => None,
        }
    }

    fn shown(page: &ModelPage) -> String {
        let now = "2026-12-22T14:05:00Z".parse().unwrap();
        let (lines, _, _) = page.lines(now, &TimeZone::UTC, 100, &DARK);
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        lines.join("\n")
    }

    /// Whether the page shows where the next letter goes.
    fn has_cursor(page: &ModelPage) -> bool {
        let now = "2026-12-22T14:05:00Z".parse().unwrap();
        let (lines, _, _) = page.lines(now, &TimeZone::UTC, 100, &DARK);
        lines.iter().any(|line| line.spans.contains(&cursor()))
    }

    use KeyCode::{Backspace, Char, Down, Enter, Esc, Left, Right, Up};

    #[test]
    fn the_highlighted_model_says_what_a_long_prompt_costs() {
        let mut page = page();
        let words = "Prompts over 272K tokens: $4.00 input, $15.00 output";
        assert!(!shown(&page).contains("Prompts over"));
        let prices = page.choices.used[0].prices.as_mut().unwrap();
        prices.long_prompts.push(LongPromptPrices {
            over_tokens: 272_000,
            input: 4.0,
            output: 15.0,
            cache_read: 0.2,
            cache_write: 5.0,
        });
        assert!(shown(&page).contains(words), "{}", shown(&page));
        press(&mut page, &[Down]);
        assert!(!shown(&page).contains("Prompts over"));
    }

    #[test]
    fn the_highlighted_model_says_when_its_peak_hours_are() {
        let time = |text: &str| text.to_owned().try_into().unwrap();
        let peak = |days: &[Day], from, to, factor| PeakHours {
            days: days.to_vec(),
            from: time(from),
            to: time(to),
            factor,
        };
        let weekdays = &Day::ALL[..5];
        let apart = [Day::Mon, Day::Wed, Day::Sun];
        let peaks = [
            peak(weekdays, "01:00", "04:00", 2.0),
            peak(&apart, "05:00", "05:30", 2.0),
            peak(weekdays, "06:00", "10:00", 2.0),
            peak(weekdays, "12:00", "24:00", 1.5),
            peak(&[Day::Sat], "00:00", "24:00", 2.0),
        ];
        assert_eq!(
            peak_words(&peaks),
            [
                "Peak hours: 2x these prices, Mon to Fri 01:00 to 04:00 and 06:00 to 10:00 UTC",
                "Peak hours: 2x these prices, Mon, Wed, Sun 05:00 to 05:30 UTC",
                "Peak hours: 1.5x these prices, Mon to Fri 12:00 to 24:00 UTC",
                "Peak hours: 2x these prices, Sat 00:00 to 24:00 UTC",
            ]
        );
        let mut page = page();
        assert!(!shown(&page).contains("Peak hours"));
        let prices = page.choices.used[0].prices.as_mut().unwrap();
        prices.peak_hours.push(peaks[0].clone());
        let words = "Peak hours: 2x these prices, Mon to Fri 01:00 to 04:00 UTC";
        assert!(shown(&page).contains(words), "{}", shown(&page));
    }

    #[test]
    fn a_page_made_anew_has_the_user_on_the_row_they_were_on() {
        let mut page = page();
        press(&mut page, &[Right]);
        let on = page.choices.used[0].profile.model.clone();
        let mut choices = made_up_choices();
        assert_ne!(choices.used[0].profile.model.effort, on.effort);
        let came = choices.used[0].clone();
        choices.used.insert(0, came);
        choices.used[0].profile.model.id = "example-8b".to_owned();
        let anew = || ModelPage::new(choices.used[1].profile.clone(), choices.clone());
        let mut after = anew();
        after.go_back_to(&page.place());
        assert_eq!(after.choices.used[after.chosen].profile.model, on);
        page.chosen = page.choices.used.len() + 1;
        let mut after = anew();
        after.go_back_to(&page.place());
        assert_eq!(after.chosen, page.chosen + 1);
    }

    #[test]
    fn a_model_that_halter_runs_says_what_its_test_told() {
        let mut choices = made_up_choices();
        let mut came = choices.used[0].clone();
        came.profile.model.provider = Provider::Local;
        came.profile.model.id = "example-8b".to_owned();
        choices.used.push(came);
        let last = choices.used.len() - 1;
        let mut page = ModelPage::new(choices.used[0].profile.clone(), choices);
        assert!(!shown(&page).contains("example-8b before its first use"));
        page.chosen = last;
        let speed = ModelSpeed {
            prompt_processing: 290,
            generation: 38,
        };
        let fast = "example-8b processes 290 tokens/s of a prompt here and generates 38 tokens/s.";
        for (tool_calls, says) in [
            (
                None,
                "Halter makes a test tool call with example-8b before its first use.",
            ),
            (Some(ToolCalls::Work), fast),
            (Some(ToolCalls::Unclear), fast),
            (
                Some(ToolCalls::Fail),
                "example-8b can't be used: it made no correct tool call in Halter's test.",
            ),
        ] {
            page.choices.used[last].test = tool_calls.map(|tool_calls| ModelTest {
                tool_calls,
                speed: Some(speed),
            });
            assert!(shown(&page).contains(says), "{}", shown(&page));
            let can_be_used = tool_calls != Some(ToolCalls::Fail);
            assert_eq!(
                picked(&press(&mut page, &[Enter])).is_some(),
                can_be_used,
                "{tool_calls:?}"
            );
        }
    }

    #[test]
    fn return_uses_the_model_the_user_is_on_at_the_effort_they_chose() {
        assert_eq!(
            picked(&press(&mut page(), &[Enter])),
            Some(("deepseek-flash", Some(Effort::High)))
        );
        assert_eq!(
            picked(&press(&mut page(), &[Down, Down, Left, Up, Down, Enter])),
            Some(("claude-example-5", Some(Effort::High)))
        );
        assert_eq!(
            picked(&press(&mut page(), &[Right, Enter])),
            Some(("deepseek-flash", Some(Effort::Max)))
        );
    }

    fn page_with_accounts() -> ModelPage {
        let mut page = page();
        let current = session_model(&mut page.picks_for);
        current.api_key_env = None;
        current.key = Some("work".to_owned());
        page.choices.used[0].profile.model.clone_from(current);
        let address = crate::stored_keys::address(current).unwrap();
        page.choices.accounts = vec![(address, vec!["personal".to_owned(), "work".to_owned()])];
        let mut new = current.clone();
        new.key = Some("personal".to_owned());
        page.choices.of_new_sessions = OfNewSessions::Saved(Some(new));
        page
    }

    #[test]
    fn the_highlighted_account_is_the_one_used_and_the_two_scopes_are_distinct() {
        let mut page = page_with_accounts();
        let text = shown(&page);
        assert!(
            text.contains("This session: deepseek-flash · DeepSeek / work"),
            "{text}"
        );
        assert!(
            text.contains("New sessions: deepseek-flash · DeepSeek / personal"),
            "{text}"
        );
        assert!(text.contains("API key: DeepSeek / work"), "{text}");
        let Asked::Use(pick) = press(&mut page, &[Enter]) else {
            panic!("expected a pick")
        };
        assert_eq!(pick.profile.model.key.as_deref(), Some("work"));
        assert_eq!(pick.counts, PickedFor::NewSessionsToo);
    }

    #[test]
    fn a_short_model_list_keeps_the_selected_key_with_the_model_row() {
        let page = page_with_accounts();
        let (lines, chosen, _) = page.lines(at(0), &TimeZone::UTC, 40, &DARK);
        let shown = lines[chosen]
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(shown.contains("deepseek-flash"), "{shown}");
        assert!(shown.contains("API key: DeepSeek / work"), "{shown}");
        assert!(
            page.keys("return", true)
                .contains(&KeyHint::new("a", "change API key"))
        );
    }

    #[test]
    fn picking_another_account_keeps_the_model_and_can_leave_new_sessions_alone() {
        for (apply, scope) in [
            (Char('s'), PickedFor::ThisSession),
            (Enter, PickedFor::NewSessionsToo),
        ] {
            let mut page = page_with_accounts();
            let effort = page.on().unwrap().profile.model.effort;
            assert_eq!(press(&mut page, &[Char('a')]), Asked::Nothing);
            let text = shown(&page);
            assert!(text.contains("Choose an API key"), "{text}");
            assert!(text.contains("work (model key)"), "{text}");
            assert!(!text.contains("DEEPSEEK_API_KEY"), "{text}");
            let Asked::Use(pick) = press(&mut page, &[Up, apply]) else {
                panic!("expected a pick")
            };
            assert_eq!(pick.profile.model.id, "deepseek-flash");
            assert_eq!(pick.profile.model.effort, effort);
            assert_eq!(pick.profile.model.key.as_deref(), Some("personal"));
            assert_eq!(pick.profile.model.api_key_env, None);
            assert_eq!(pick.counts, scope);
        }
    }

    /// The page of `page_with_accounts`, where a variable has a key for the same address too.
    fn page_with_accounts_and_a_variable() -> ModelPage {
        let mut page = page_with_accounts();
        let address = page.choices.accounts[0].0.clone();
        page.choices.key_variables = vec![(address, "MADE_UP_KEY".to_owned())];
        page
    }

    #[test]
    fn a_model_on_a_saved_key_can_go_back_to_the_environment_variable() {
        for (apply, scope) in [
            (Char('s'), PickedFor::ThisSession),
            (Enter, PickedFor::NewSessionsToo),
        ] {
            let mut page = page_with_accounts_and_a_variable();
            press(&mut page, &[Char('a')]);
            let text = shown(&page);
            assert!(text.contains("work (model key)"), "{text}");
            assert!(text.contains("MADE_UP_KEY (environment)"), "{text}");
            let row = text.lines().find(|line| line.contains('❯')).unwrap();
            assert!(row.contains("work"), "it opens on the key in use: {text}");
            let hints = page.keys("return", false);
            press(&mut page, &[Down]);
            assert_eq!(page.keys("return", false), hints);
            let Asked::Use(pick) = press(&mut page, &[Down, apply]) else {
                panic!("expected a pick")
            };
            assert_eq!(pick.profile.model.key, None);
            assert_eq!(
                pick.profile.model.api_key_env.as_deref(),
                Some("MADE_UP_KEY")
            );
            assert_eq!(pick.counts, scope);
        }
    }

    #[test]
    fn the_list_of_keys_opens_on_the_variable_that_the_model_goes_by() {
        let mut page = page_with_accounts_and_a_variable();
        let address = page.choices.accounts[0].0.clone();
        let other = (address, "OTHER_KEY".to_owned());
        page.choices.key_variables.insert(0, other);
        page.choices.may_manage_keys = true;
        for model in [
            session_model(&mut page.picks_for),
            &mut page.choices.used[0].profile.model,
        ] {
            model.key = None;
            model.api_key_env = Some("MADE_UP_KEY".to_owned());
        }
        press(&mut page, &[Char('a')]);
        let text = shown(&page);
        let row = text.lines().find(|line| line.contains('❯')).unwrap();
        assert!(
            row.contains("MADE_UP_KEY (environment, model key)"),
            "{text}"
        );
        assert_eq!(text.matches("model key").count(), 1, "{text}");
        assert!(text.contains("OTHER_KEY (environment)"), "{text}");
        assert_eq!(press(&mut page, &[Down, Char('s')]), Asked::Nothing);
        assert_eq!(press(&mut page, &[Enter]), Asked::AddAccount("DeepSeek"));
    }

    #[test]
    fn before_the_first_session_no_key_is_for_this_session_only() {
        let mut page = page_with_accounts_and_a_variable();
        page.picks_for = PicksFor::FirstSession;
        press(&mut page, &[Char('a')]);
        assert_eq!(press(&mut page, &[Char('s')]), Asked::Nothing);
        assert!(shown(&page).contains("Choose an API key"));
        assert!(matches!(press(&mut page, &[Enter]), Asked::Use(_)));
    }

    #[test]
    fn a_variable_is_another_key_only_for_a_model_on_a_saved_one_at_its_address() {
        let mut page = page_with_accounts_and_a_variable();
        page.choices.accounts.clear();
        assert_eq!(press(&mut page, &[Enter]), Asked::Nothing);
        assert!(shown(&page).contains("MADE_UP_KEY (environment)"));

        let mut page = page_with_accounts_and_a_variable();
        page.choices.accounts.clear();
        page.choices.key_variables[0].0 = KeyAddress::of("https://other.example").unwrap();
        assert!(!page.can_choose_account());

        let mut page = page_with_accounts_and_a_variable();
        page.choices.accounts.clear();
        page.choices.used[0].profile.model.key = None;
        for variable in ["MADE_UP_KEY", "UNSET_KEY"] {
            page.choices.used[0].profile.model.api_key_env = Some(variable.to_owned());
            assert!(!page.can_choose_account());
        }
    }

    #[test]
    fn account_selection_does_not_offer_other_origins_or_saving_with_a_flag() {
        let mut page = page_with_accounts();
        let mut other = page.on().unwrap().clone();
        other.inherits_key = true;
        other.profile.model.base_url = Some("https://api.deepseek.com:9443/v1".to_owned());
        other.profile.model.key = Some("other".to_owned());
        assert_eq!(
            page.account_choices(&other.profile.model),
            [] as [String; 0]
        );
        assert_eq!(page.selector_for(&other).key.as_deref(), Some("other"));
        page.choices.of_new_sessions = OfNewSessions::FromFlag("--profile");
        let Asked::Use(pick) = press(&mut page, &[Char('a'), Up, Enter]) else {
            panic!("expected a pick")
        };
        assert_eq!(pick.counts, PickedFor::ThisSession);
        assert_eq!(pick.profile.model.key.as_deref(), Some("personal"));
    }

    #[test]
    fn only_a_catalog_row_inherits_a_selector_at_the_same_origin() {
        let page = page_with_accounts();
        let mut choice = page.on().unwrap().clone();
        choice.profile.model.id = "another-model".to_owned();
        choice.profile.model.key = Some("personal".to_owned());
        assert_eq!(page.selector_for(&choice).key.as_deref(), Some("personal"));
        choice.inherits_key = true;
        assert_eq!(page.selector_for(&choice).key.as_deref(), Some("work"));
    }

    #[test]
    fn a_missing_account_opens_the_picker_and_saving_a_key_does_not_apply_it() {
        let mut page = page_with_accounts();
        page.choices.may_manage_keys = true;
        session_model(&mut page.picks_for).key = Some("missing".to_owned());
        page.choices.used[0].profile.model.key = Some("missing".to_owned());
        assert!(shown(&page).contains("Choose a key"));
        assert_eq!(press(&mut page, &[Enter]), Asked::Nothing);
        assert_eq!(
            press(&mut page, &[Down, Down, Enter]),
            Asked::AddAccount("DeepSeek")
        );
        page.account_added("extra");
        assert_eq!(page.now().unwrap().model.key.as_deref(), Some("missing"));
        let Asked::Use(pick) = press(&mut page, &[Char('s')]) else {
            panic!("expected a pick")
        };
        assert_eq!(pick.profile.model.key.as_deref(), Some("extra"));
    }

    #[test]
    fn a_missing_named_account_without_alternatives_is_not_kept_as_the_default() {
        let mut page = page_with_accounts();
        page.choices.accounts.clear();
        assert!(shown(&page).contains("Key unavailable"));
        assert_eq!(page.take_key(Enter), Asked::Nothing);
        let Named::Page(page) = page.named("deepseek-flash") else {
            panic!("an unavailable key cannot be picked")
        };
        assert_eq!(page.found(), ["deepseek-flash"]);
    }

    #[test]
    fn an_account_choice_keeps_the_server_consent_and_its_scope() {
        let mut page = page_with_servers();
        let choice = page
            .choices
            .all()
            .into_iter()
            .find(|choice| choice.profile.model.id == "example-cloud:397b")
            .unwrap()
            .clone();
        let address = crate::stored_keys::address(&choice.profile.model).unwrap();
        page.choices.accounts = vec![(address, vec!["work".to_owned()])];
        assert_eq!(
            page.use_choice(&choice, PickedFor::NewSessionsToo, true),
            Asked::Nothing
        );
        assert_eq!(page.take_key(Enter), Asked::Nothing);
        assert!(page.asks_first());
        page.drawn_at(at(0), true);
        let Asked::Use(pick) = page.take_key(Char('y')) else {
            panic!("expected a pick")
        };
        assert_eq!(pick.profile.model.key.as_deref(), Some("work"));
        assert_eq!(pick.counts, PickedFor::ThisSession);
    }

    #[test]
    fn a_provider_opens_the_list_of_its_models() {
        let mut page = page();
        let to_deepseek = [Down, Down, Down, Down, Down, Down, Enter];
        assert_eq!(press(&mut page, &to_deepseek), Asked::Nothing);
        let text = shown(&page);
        assert!(text.contains("Models from DeepSeek"), "{text}");
        assert!(text.contains("3 models match."), "{text}");
        assert!(!text.contains("Runs on"), "{text}");
        assert!(!text.contains("claude"), "{text}");
        assert_eq!(
            picked(&press(&mut page, &[Down, Right, Enter])),
            Some(("deepseek-flash", Some(Effort::Max)))
        );
        // The arrows move back as well.
        assert_eq!(
            picked(&press(&mut page, &[Down, Up, Left, Enter])),
            Some(("deepseek-flash", Some(Effort::High)))
        );
        // Back on the same row.
        press(&mut page, &[Esc, Enter]);
        assert!(shown(&page).contains("Models from DeepSeek"));
    }

    #[test]
    fn a_model_that_came_shows_once_the_user_has_done_what_they_do() {
        let mut idle = page();
        assert!(idle.a_model_came());
        assert_eq!(press(&mut idle, &[Down]), Asked::Nothing);

        let mut searching = page();
        press(&mut searching, &[Char('/'), Char('d')]);
        assert!(!searching.a_model_came());
        assert_eq!(press(&mut searching, &[Esc]), Asked::Nothing);
        assert_eq!(press(&mut searching, &[Esc]), Asked::FindAgain);

        let choices = made_up_choices_with_keys_to_add();
        let mut adding = ModelPage::new(choices.used[0].profile.clone(), choices);
        press(&mut adding, &[Down; 20]);
        press(&mut adding, &[Enter]);
        assert!(!adding.a_model_came());
        assert_eq!(press(&mut adding, &[Esc]), Asked::FindAgain);
    }

    #[test]
    fn a_search_goes_by_every_word_in_the_name_or_the_provider() {
        let mut page = page();
        press(&mut page, &[Char('/')]);
        write(&mut page, "DEEP chat");
        let text = shown(&page);
        assert!(text.contains("1 model matches."), "{text}");
        assert_eq!(picked(&page.take_key(Enter)), Some(("deepseek-chat", None)));
        write(&mut page, "x");
        assert!(shown(&page).contains("No model matches."));
        assert_eq!(page.take_key(Enter), Asked::Nothing);
        assert_eq!(page.keys("return", false), []);
        press(&mut page, &[Backspace]);
        assert!(shown(&page).contains("1 model matches."));

        assert_eq!(page.escape(), "clear the search");
        press(&mut page, &[Esc]);
        assert_eq!(page.escape(), "go back");
        page.take_paste("  anthropic\nsecond line");
        assert_eq!(
            picked(&page.take_key(Enter)),
            Some(("claude-example-5", Some(Effort::Max)))
        );
        assert_eq!(press(&mut page, &[Esc, Esc]), Asked::Nothing);
        assert_eq!(page.escape(), "close");
        assert_eq!(page.take_key(Esc), Asked::Close);
    }

    #[test]
    fn a_name_that_one_model_alone_has_needs_no_page() {
        let one = |name: &str| match page().named(name) {
            Named::One(picked) => Some(picked.profile.model.id),
            Named::Page(_) => None,
        };
        assert_eq!(one("claude").as_deref(), Some("claude-example-5"));
        assert_eq!(one("deepseek-chat").as_deref(), Some("deepseek-chat"));
        assert_eq!(one("deepseek"), None);
        assert_eq!(one("opus"), None);
        let Named::Page(page) = page().named("deepseek") else {
            panic!("two models have it");
        };
        assert!(shown(&page).contains("3 models match."));
    }

    #[test]
    fn a_whole_name_counts_before_a_part_of_another() {
        let mut choices = made_up_choices();
        let mut longer = choices.providers[1].models[0].clone();
        longer.profile.model.id.push_str("-large");
        choices.providers[1].models.push(longer);
        let page = ModelPage::new(choices.used[0].profile.clone(), choices);
        let Named::One(picked) = page.named("deepseek-chat") else {
            panic!("one model has the whole name");
        };
        assert_eq!(picked.profile.model.id, "deepseek-chat");
    }

    #[test]
    fn the_headings_above_a_row_end_where_the_first_row_of_its_table_begins() {
        let mut page = page();
        let drawn = |page: &ModelPage| {
            let now = "2026-12-22T14:05:00Z".parse().unwrap();
            let (_, chosen, headings) = page.lines(now, &TimeZone::UTC, 100, &DARK);
            (chosen.start, headings)
        };
        let (first, headings) = drawn(&page);
        assert_eq!(headings, first);
        press(&mut page, &[Down]);
        assert_eq!(drawn(&page), (first + 1, first));
        let used = page.choices.used.len();
        while page.chosen < used {
            press(&mut page, &[Down]);
        }
        let (provider, headings) = drawn(&page);
        assert!(provider > first + used, "{provider}");
        assert_eq!(headings, provider);
    }

    #[test]
    fn a_search_too_long_for_its_row_shows_its_end_and_the_cursor() {
        let mut page = page();
        press(&mut page, &[Char('/')]);
        let now = "2026-12-22T14:05:00Z".parse().unwrap();
        for typed in 1..=200 {
            let letter = char::from(b'a' + u8::try_from(typed % 26).unwrap());
            page.take_key(Char(letter));
            let (lines, _, _) = page.lines(now, &TimeZone::UTC, 100, &DARK);
            let row = lines
                .iter()
                .find(|line| {
                    line.spans
                        .iter()
                        .any(|span| span.style.add_modifier.contains(Modifier::REVERSED))
                })
                .unwrap();
            assert_eq!(row.width(), 100, "{typed}");
            let text = row.to_string();
            let end = format!("{letter}{}", " ".repeat(1 + MARGIN));
            assert!(text.trim_end().ends_with(letter), "{typed}: {text}");
            assert!(text.contains(&end), "{typed}: {text}");
        }
        assert!(shown(&page).contains(marks::BAR));
    }

    #[test]
    fn a_model_with_levels_and_none_chosen_shows_the_default() {
        let mut choices = made_up_choices();
        choices.used[2].profile.model.effort = None;
        assert_ne!(choices.used[2].efforts, []);
        let page = ModelPage::new(choices.used[0].profile.clone(), choices);
        assert!(shown(&page).contains(" default "));
    }

    #[test]
    fn another_effort_for_the_model_in_use_warns_of_the_cache() {
        let mut page = page();
        assert!(!shown(&page).contains("prompt cache"));
        press(&mut page, &[Right]);
        assert!(in_a_row(&page).contains("can empty the prompt cache"));
        press(&mut page, &[Down, Down, Left]);
        assert!(!shown(&page).contains("prompt cache"));
    }

    /// What the page shows, with each line break as one space.
    fn in_a_row(page: &ModelPage) -> String {
        let text = shown(page);
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn page_with_servers() -> ModelPage {
        let choices = made_up_choices_with_servers();
        ModelPage::new(choices.used[0].profile.clone(), choices)
    }

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds).unwrap()
    }

    #[test]
    fn a_model_on_this_machine_is_used_only_after_a_yes_to_its_server() {
        let mut page = page_with_servers();
        press(&mut page, &[Down, Down, Down]);
        assert_eq!(page.take_key(Enter), Asked::Nothing);
        let text = shown(&page);
        assert!(
            text.contains("Send this session to Ollama on this Mac?"),
            "{text}"
        );
        assert!(text.contains("remembers your yes"), "{text}");
        assert_eq!(page.escape(), "go back");

        // No other key answers, and neither does a yes to what was not all in sight.
        assert_eq!(press(&mut page, &[Enter, Char('n'), Down]), Asked::Nothing);
        page.drawn_at(at(0), false);
        assert_eq!(page.take_key(Char('y')), Asked::NotInSight);
        // The time to read it starts when all of it is in sight.
        page.drawn_at(at(10), true);
        page.drawn_at(at(10), true);
        assert!(!page.takes_key_at(Char('y'), at(10)));
        assert!(page.takes_key_at(Esc, at(10)));
        page.drawn_at(at(11), true);
        assert!(page.takes_key_at(Char('y'), at(11)));
        let Asked::Use(picked) = page.take_key(Char('y')) else {
            panic!("a yes uses the model");
        };
        assert_eq!(picked.profile.model.id, "example-coder:35b");
        let agreed = picked.agreed.unwrap();
        assert_eq!(agreed.base_url.as_str(), "http://127.0.0.1:11434/v1");

        assert_eq!(page.take_key(Esc), Asked::Nothing);
        assert!(shown(&page).contains("Choose a model"));
        assert!(page.takes_key_at(Enter, at(0)));
    }

    #[test]
    fn the_question_says_where_the_conversation_may_go() {
        let asks = |name: &str| match page_with_servers().named(name) {
            Named::Page(page) => in_a_row(&page),
            Named::One(_) => panic!("{name} has a question first"),
        };
        let cloud = asks("example-cloud:397b");
        assert!(
            cloud.contains("runs on Ollama's servers, so the conversation leaves"),
            "{cloud}"
        );
        assert!(!cloud.contains("remembers your yes"), "{cloud}");
        let unknown = asks("example-unknown");
        assert!(
            unknown.contains("can't tell which program it is"),
            "{unknown}"
        );
        assert!(
            unknown.contains("can't tell whether it passes"),
            "{unknown}"
        );
    }

    /// The page that takes a key for the first provider without one.
    fn page_for_a_key() -> ModelPage {
        let choices = made_up_choices_with_keys_to_add();
        let mut page = ModelPage::new(choices.used[0].profile.clone(), choices);
        press(&mut page, &[Down; 20]);
        press(&mut page, &[Enter]);
        page
    }

    #[test]
    fn the_keys_go_up_and_down_the_providers_that_a_key_can_be_added_for() {
        let mut page = page_for_a_key();
        let first = shown(&page);
        press(&mut page, &[Down]);
        assert_ne!(shown(&page), first);
        press(&mut page, &[Up]);
        assert_eq!(shown(&page), first);
    }

    #[test]
    fn a_pasted_key_is_tested_and_never_shown() {
        let mut page = page_for_a_key();
        assert!(shown(&page).contains("platform.openai.com/api-keys"));
        assert_eq!(page.escape(), "go back");
        press(&mut page, &[Enter]);
        assert!(!page.is_testing_a_key());
        assert!(has_cursor(&page));
        page.take_paste("a-made-up-key-of-before");
        page.take_paste(" made-up-ke\n");
        press(&mut page, &[Char('y'), Char('x'), Backspace]);
        let text = shown(&page);
        assert!(text.contains(&"•".repeat(11)), "{text}");
        assert!(!text.contains(&"•".repeat(12)), "{text}");
        assert!(!format!("{text}{page:?}").contains("made-up-k"), "{text}");
        assert_eq!(page.keys("return", true).len(), 1);

        let asked = page.take_key(Enter);

        let Asked::TestKey(of, key) = asked else {
            panic!("the key is to be tested: {asked:?}");
        };
        assert_eq!((of.provider.name, of.is_stored), ("OpenAI", false));
        assert_eq!(key.expose(), "made-up-key");
        assert!(page.is_testing_a_key());
        assert_eq!(page.keys("return", false), []);
        // Nothing changes the key that is out for its test.
        page.take_paste("another");
        press(&mut page, &[Char('x'), Backspace, Enter]);
        assert!(page.is_testing_a_key());
        assert!(shown(&page).contains("Halter asks OpenAI about the key."));
        assert!(!has_cursor(&page));

        page.key_not_saved("OpenAI rejected this key.".to_owned());
        assert!(!page.is_testing_a_key());
        assert!(shown(&page).contains("OpenAI rejected this key."));
        assert!(matches!(page.take_key(Enter), Asked::TestKey(_, again) if again == key));
        assert_eq!(page.escape(), "go back without saving");
        press(&mut page, &[Esc]);
        assert!(!page.is_testing_a_key());
        assert!(shown(&page).contains("Make a key at"));
        press(&mut page, &[Esc]);
        assert!(shown(&page).contains("Choose a model"));
    }

    #[test]
    fn what_can_be_no_key_is_not_sent_anywhere() {
        let mut page = page_for_a_key();
        press(&mut page, &[Enter, Enter]);
        assert!(!shown(&page).contains("This is no API key"));
        page.take_paste("two words");
        assert_eq!(page.take_key(Enter), Asked::Nothing);
        assert!(!page.is_testing_a_key());
        assert!(shown(&page).contains("This is no API key"));
        page.take_paste("words");
        assert!(!shown(&page).contains("This is no API key"));
    }

    #[test]
    fn a_new_key_for_a_provider_with_a_stored_one_says_that_it_goes() {
        let mut page = page_for_a_key();
        press(&mut page, &[Up, Down, Down, Down, Enter]);
        assert!(shown(&page).contains("takes the place of the key that is saved now"));
        assert!(shown(&page).contains("Add an API key for DeepSeek"));
        page.take_paste("made-up-key");
        assert!(matches!(page.take_key(Enter), Asked::TestKey(of, _) if of.is_stored));
        let mut page = page_for_a_key();
        press(&mut page, &[Down; 40]);
        press(&mut page, &[Up, Down, Enter]);
        let last = KNOWN_PROVIDERS.last().unwrap().name;
        assert!(shown(&page).contains(&format!("Add an API key for {last}")));
        assert!(!shown(&page).contains("takes the place"));
    }

    #[test]
    fn the_row_that_adds_a_key_stands_last_and_only_where_one_can_be_stored() {
        let choices = made_up_choices_with_keys_to_add();
        let mut page = ModelPage::new(choices.used[0].profile.clone(), choices);
        press(&mut page, &[Down; 20]);
        assert!(
            in_a_row(&page).contains("Add an API key For OpenAI,"),
            "{}",
            in_a_row(&page)
        );
        let hints = page.keys("return", false);
        assert!(hints.contains(&KeyHint::new("return", "choose a provider")));
        press(&mut page, &[Up]);
        let hints = page.keys("return", false);
        assert!(hints.contains(&KeyHint::new("return", "see its models")));

        let choices = made_up_choices();
        let mut page = ModelPage::new(choices.used[0].profile.clone(), choices);
        assert!(!shown(&page).contains("Or add another"));
        press(&mut page, &[Down; 20]);
        press(&mut page, &[Enter]);
        assert!(shown(&page).contains("Models from DeepSeek"));
    }

    #[test]
    fn the_row_that_adds_a_key_names_a_few_providers() {
        let keys = made_up_choices_with_keys_to_add().keys_to_add.providers;
        let new: Vec<_> = keys.iter().filter(|of| !of.is_stored).copied().collect();
        let names: Vec<_> = new.iter().map(|of| of.provider.name).collect();
        let words = add_key::words_for;
        let first = names[..3].join(", ");
        assert_eq!(
            words(&keys),
            format!("For {first} and {} more.", new.len() - 3)
        );
        assert_eq!(words(&new[..1]), format!("For {}.", names[0]));
        let three = format!("For {}, {} and {}.", names[0], names[1], names[2]);
        assert_eq!(words(&new[..3]), three);
        let stored: Vec<_> = keys.into_iter().filter(|of| of.is_stored).collect();
        assert_eq!(words(&stored), "In place of one that Halter saved.");
    }

    #[test]
    fn before_the_first_session_a_model_can_only_be_the_one_of_new_sessions() {
        let mut page = ModelPage::before_the_first_session(made_up_choices());
        assert!(shown(&page).contains("Choose a model to start with"));
        assert!(!shown(&page).contains("This session"));
        assert_eq!(page.escape(), "leave Halter");
        let hints = page.keys("return", false);
        assert!(hints.contains(&KeyHint::new("return", "start with this model")));
        assert!(
            !hints
                .iter()
                .any(|hint| *hint == KeyHint::new("s", "use it in this session only"))
        );
        assert_eq!(page.take_key(Char('s')), Asked::Nothing);
        assert_eq!(page.take_key(Char('e')), Asked::Nothing);
        let Asked::Use(picked) = page.take_key(Enter) else {
            panic!("a model was picked");
        };
        assert_eq!(picked.counts, PickedFor::NewSessionsToo);
    }

    #[test]
    fn the_page_goes_to_the_models_of_a_provider_by_its_name() {
        let mut page = page();
        page.open_provider("Nobody");
        assert!(shown(&page).contains("Choose a model"));
        page.open_provider("DeepSeek");
        assert!(shown(&page).contains("Models from DeepSeek"));
    }

    #[test]
    fn a_server_lists_what_halter_cannot_use_and_says_why() {
        let mut page = page_with_servers();
        let to_ollama = [Down; 6];
        press(&mut page, &to_ollama);
        press(&mut page, &[Enter]);
        let text = shown(&page);
        assert!(text.contains("Models in Ollama on this Mac"), "{text}");
        assert!(
            text.contains("yes, but it runs on Ollama's servers"),
            "{text}"
        );
        assert!(text.contains("can't verify the files"), "{text}");
        assert!(!text.contains("so the conversation leaves"), "{text}");

        press(&mut page, &[Down, Down]);
        assert!(shown(&page).contains("Halter needs a model with tool calling."));
        assert_eq!(page.take_key(Enter), Asked::Nothing);
        assert!(
            shown(&page).contains("Models in Ollama"),
            "it can't be used"
        );
        assert_eq!(page.keys("return", false), []);
        press(&mut page, &[Down]);
        assert!(shown(&page).contains("example-small:35b is set to 4K"));
        press(&mut page, &[Down]);
        assert!(in_a_row(&page).contains("only once the model is loaded"));
        press(&mut page, &[Up, Up, Up]);
        assert!(!shown(&page).contains("can't verify the files"));
        assert!(in_a_row(&page).contains("so the conversation leaves this machine."));
    }

    #[test]
    fn a_used_model_that_became_unusable_says_why_and_is_not_picked() {
        let mut choices = made_up_choices_with_servers();
        choices
            .used
            .insert(1, choices.providers[2].models[3].clone());
        let mut page = ModelPage::new(choices.used[0].profile.clone(), choices);
        assert!(!shown(&page).contains("is set to 4K"));
        press(&mut page, &[Down]);
        assert!(shown(&page).contains("example-small:35b is set to 4K"));
        assert_eq!(page.take_key(Enter), Asked::Nothing);
        assert!(shown(&page).contains("Choose a model"));
    }

    #[test]
    fn a_yes_to_a_model_that_leaves_the_machine_is_not_remembered() {
        let Named::Page(mut page) = page_with_servers().named("example-cloud:397b") else {
            panic!("it has a question first");
        };
        assert!(page.asks_first());
        page.drawn_at(at(0), true);
        let Asked::Use(picked) = page.take_key(Char('y')) else {
            panic!("a yes uses the model");
        };
        assert_eq!(picked.agreed, None);
        assert_eq!(picked.counts, PickedFor::ThisSession);
    }

    #[test]
    fn the_model_in_use_needs_no_second_yes() {
        let mut choices = made_up_choices_with_servers();
        let cloud = choices.providers[2].models[1].clone();
        choices.used.insert(0, cloud.clone());
        let mut page = ModelPage::new(cloud.profile, choices);
        assert!(picked(&page.take_key(Enter)).is_some());
    }

    #[test]
    fn a_search_of_all_models_leaves_out_what_cannot_be_used() {
        let mut page = page_with_servers();
        press(&mut page, &[Char('/')]);
        write(&mut page, "ollama");
        assert!(shown(&page).contains("2 models match."));
    }

    #[test]
    fn w_does_not_open_a_page_and_r_refreshes_the_list() {
        let mut page = page_with_servers();
        let before = page.clone();
        assert_eq!(page.take_key(Char('w')), Asked::Nothing);
        assert_eq!(page, before);
        for narrow in [true, false] {
            assert!(
                !page
                    .keys("return", narrow)
                    .iter()
                    .any(|hint| hint.key == "w")
            );
        }
        assert_eq!(page.take_key(Char('r')), Asked::FindAgain);
    }

    #[test]
    fn a_context_window_is_named_as_people_name_it() {
        let words = [65_536, 128_000, 1_048_576, 200_000, 1_000_000, 4_096].map(window_words);
        assert_eq!(words, ["64K", "128K", "1M", "200K", "1M", "4K"]);
    }

    #[test]
    fn a_price_has_the_decimals_it_needs() {
        let words = [0.0, 3.0, 0.3, 0.125, 0.0065, 12.5].map(price_words);
        assert_eq!(
            words,
            ["free", "$3.00", "$0.30", "$0.125", "$0.0065", "$12.50"]
        );
    }

    #[test]
    fn the_keys_are_those_that_do_something_on_the_row() {
        let keys = |page: &ModelPage| {
            let keys = page.keys("return", false).into_iter().map(|hint| hint.key);
            keys.collect::<Vec<_>>().join(" ")
        };
        let mut page = page();
        assert_eq!(keys(&page), "return s ← → / e");
        press(&mut page, &[Down]);
        assert_eq!(keys(&page), "return s / e");
        press(&mut page, &[Down, Down]);
        assert_eq!(keys(&page), "return / e");
        press(&mut page, &[Char('/')]);
        assert_eq!(keys(&page), "return ↓ ← →");
        press(&mut page, &[Down]);
        assert_eq!(keys(&page), "return s");
        let mut page = page_from_a_flag();
        assert_eq!(keys(&page), "return ← → /");
        press(&mut page, &[Char('/'), Down]);
        assert_eq!(keys(&page), "return");
    }

    /// The page of a session that was started with `--profile`.
    fn page_from_a_flag() -> ModelPage {
        let choices = made_up_choices().with_nothing_saved("--profile");
        ModelPage::new(choices.used[0].profile.clone(), choices)
    }

    /// Where the picked model counts.
    fn counts(asked: &Asked) -> Option<PickedFor> {
        match asked {
            Asked::Use(picked) => Some(picked.counts),
            Asked::Nothing
            | Asked::Edit
            | Asked::ManageKeys
            | Asked::Close
            | Asked::FindAgain
            | Asked::NotInSight
            | Asked::TestKey(..)
            | Asked::Hub(_)
            | Asked::AddAccount(_)
            | Asked::Download(_) => None,
        }
    }

    #[test]
    fn return_counts_for_new_sessions_too_and_s_for_this_one_alone() {
        let (all, this) = (
            Some(PickedFor::NewSessionsToo),
            Some(PickedFor::ThisSession),
        );
        assert_eq!(counts(&press(&mut page(), &[Down, Enter])), all);
        assert_eq!(counts(&press(&mut page(), &[Down, Char('s')])), this);
        let on_a_provider = press(&mut page(), &[Down, Down, Down, Char('s')]);
        assert_eq!(on_a_provider, Asked::Nothing);
        let Named::One(picked) = page().named("claude") else {
            panic!("one model has it");
        };
        assert_eq!(Some(picked.counts), all);

        // Nothing is saved where a flag says what new sessions use.
        assert_eq!(counts(&page_from_a_flag().take_key(Enter)), this);
        assert_eq!(page_from_a_flag().take_key(Char('s')), Asked::Nothing);
        assert_eq!(page_from_a_flag().take_key(Char('e')), Asked::Nothing);
        assert_eq!(page().take_key(Char('e')), Asked::Edit);
    }

    #[test]
    fn a_yes_to_a_server_counts_where_the_key_before_it_said() {
        for (key, wanted) in [
            (Enter, PickedFor::NewSessionsToo),
            (Char('s'), PickedFor::ThisSession),
        ] {
            let mut page = page_with_servers();
            press(&mut page, &[Char('/')]);
            write(&mut page, "ollama");
            assert_eq!(press(&mut page, &[Down, Up, key]), Asked::Nothing);
            page.drawn_at("2026-12-22T14:05:00Z".parse().unwrap(), true);
            assert_eq!(counts(&page.take_key(Char('y'))), Some(wanted));
        }
    }

    #[test]
    fn s_is_a_letter_of_the_search_until_the_user_goes_to_the_list() {
        let mut page = page();
        press(&mut page, &[Char('/')]);
        write(&mut page, "deeps");
        assert!(shown(&page).contains("3 models match."));
        let on_the_second = press(&mut page, &[Down, Char('s')]);
        assert_eq!(counts(&on_the_second), Some(PickedFor::ThisSession));
        for back in [Backspace, Char('p'), Esc] {
            press(&mut page, &[Down, back]);
            assert_eq!(page.take_key(Char('s')), Asked::Nothing, "{back:?}");
        }
        press(&mut page, &[Down]);
        page.take_paste("eek");
        assert_eq!(page.take_key(Char('s')), Asked::Nothing);
        // In the list the row of the search has no cursor.
        let has_cursor = |page: &ModelPage| {
            let now = "2026-12-22T14:05:00Z".parse().unwrap();
            let (lines, _, _) = page.lines(now, &TimeZone::UTC, 100, &DARK);
            let mut spans = lines.iter().flat_map(|line| &line.spans);
            spans.any(|span| span.style.add_modifier.contains(Modifier::REVERSED))
        };
        assert!(has_cursor(&page));
        press(&mut page, &[Down]);
        assert!(!has_cursor(&page));
    }

    #[test]
    fn the_page_says_which_model_new_sessions_use() {
        let mut choices = made_up_choices();
        let page = |choices: &ModelChoices| {
            in_a_row(&ModelPage::new(
                choices.used[0].profile.clone(),
                choices.clone(),
            ))
        };
        assert!(page(&choices).contains("New sessions: deepseek-flash"));
        let claude = choices.used[2].profile.model.clone();
        choices.of_new_sessions = OfNewSessions::Saved(Some(claude));
        let shown = page(&choices);
        assert!(shown.contains("This session: deepseek-flash"), "{shown}");
        assert!(shown.contains("New sessions: claude-example-5"), "{shown}");
        choices.of_new_sessions = OfNewSessions::Saved(None);
        assert!(!page(&choices).contains("New sessions:"));
        let says = "Changes are for this session only because Halter started with --profile.";
        assert!(page(&choices.with_nothing_saved("--profile")).contains(says));
    }

    #[test]
    fn hosted_models_are_hidden_where_only_local_ones_are_allowed() {
        let only_local = OnlyLocal {
            by_user: false,
            by_project: true,
        };
        let shown = |page: &ModelPage| {
            let words = shown(page);
            words.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let choices = made_up_choices_with_servers().kept_to(only_local);
        let now = choices.providers[0].models[0].profile.clone();
        let page = ModelPage::new(now.clone(), choices.clone());
        let screen = shown(&page);
        let says = "This project's policy file allows only local models, so hosted ones are hidden \
                    and web search is off.";
        assert!(screen.contains(says), "{screen}");
        assert!(screen.contains("Ollama on this Mac"), "{screen}");
        for hosted in ["Anthropic", "DeepSeek", "Add an API key"] {
            assert!(!screen.contains(hosted), "{screen}");
        }
        let everything = made_up_choices_with_servers().kept_to(OnlyLocal::default());
        assert!(shown(&ModelPage::new(now, everything)).contains("Anthropic"));

        // One that Ollama runs in its cloud stays in the list, and says why it can't be picked.
        let cloud = choices.providers[0].models.iter();
        let cannot: Vec<_> = cloud.filter_map(ModelChoice::cannot).collect();
        assert!(cannot.contains(&WhyNot::OnlyLocal), "{cannot:?}");

        let first = shown(&ModelPage::before_the_first_session(choices.clone()));
        assert!(first.contains(says), "{first}");
        assert!(first.contains("These are ready to use."), "{first}");
        let none = ModelChoices {
            providers: Vec::new(),
            used: Vec::new(),
            ..choices
        };
        let first = shown(&ModelPage::before_the_first_session(none));
        assert!(first.contains("Start a model server"), "{first}");
        assert!(!first.contains("OPENAI_API_KEY"), "{first}");
    }

    /// The page for the advisor of a session on `deepseek-flash`, with `advisor` as the one of now.
    fn page_for_the_advisor(choices: ModelChoices, advisor: Option<ModelSettings>) -> ModelPage {
        let session = Some(choices.used[0].profile.model.clone());
        ModelPage::for_the_advisor(choices, BesideTheAdvisor { session, advisor })
    }

    fn top_list(page: &ModelPage) -> Vec<&str> {
        let used = page.choices.used.iter();
        used.map(|choice| choice.profile.model.id.as_str())
            .collect()
    }

    #[test]
    fn the_advisor_of_now_comes_first_and_the_sessions_own_model_is_left_out() {
        let choices = made_up_choices();
        assert_eq!(choices.used[0].profile.model.id, "deepseek-flash");
        let mut other = choices.used[1].profile.model.clone();
        let before = page_for_the_advisor(choices.clone(), None);
        assert!(!top_list(&before).contains(&"deepseek-flash"));
        assert_eq!(top_list(&before)[0], other.id);

        // One that no session has used is found in the list of its provider.
        let mut listed = choices.providers.iter().flat_map(|it| &it.models);
        let used = |id: &str| choices.used.iter().any(|it| it.profile.model.id == id);
        let listed = listed.find(|it| !used(&it.profile.model.id)).unwrap();
        other.clone_from(&listed.profile.model);
        other.effort = Some(Effort::Low);
        other.api_key_env = Some("ADVICE_KEY".to_owned());
        let mut page = page_for_the_advisor(choices, Some(other.clone()));
        assert_eq!(top_list(&page)[0], other.id);
        assert_eq!(top_list(&page).len(), top_list(&before).len() + 1);
        let words = in_a_row(&page);
        assert!(words.contains("Choose the advisor's model"), "{words}");
        assert!(words.contains("This session: deepseek-flash"), "{words}");
        assert!(
            words.contains(&format!("Advisor: {}, low", other.id)),
            "{words}"
        );
        let Asked::Use(picked) = page.take_key(Enter) else {
            panic!("return uses the advisor of now");
        };
        // It keeps its own key, whatever sessions use for the same model.
        assert_eq!(picked.profile.model, other);
    }

    #[test]
    fn the_advisor_of_now_keeps_its_own_key_for_a_model_that_sessions_use_with_another() {
        let choices = made_up_choices();
        let mut advisor = choices.used[1].profile.model.clone();
        assert!(!choices.used[1].inherits_key);
        advisor.api_key_env = None;
        advisor.key = Some("advice".to_owned());
        let page = page_for_the_advisor(choices, Some(advisor));
        let first = &page.choices.used[0].profile.model;
        assert_eq!(first.key.as_deref(), Some("advice"));
        assert_eq!(first.api_key_env, None);
    }

    #[test]
    fn a_key_is_called_the_advisors_only_on_its_page() {
        let mut of_the_session = page_with_accounts();
        let session = of_the_session.now().map(|now| now.model.clone());
        let mut page = page_for_the_advisor(of_the_session.choices.clone(), session);
        let second = |page: &mut ModelPage| {
            press(page, &[Char('a')]);
            page.keys("return", true)[1].does.clone()
        };
        assert_eq!(second(&mut page), "use this key for the advisor");
        assert_eq!(second(&mut of_the_session), "use here + new sessions");
    }

    #[test]
    fn the_advisors_page_says_where_only_local_models_are_allowed_and_where_there_is_none() {
        let only_local = OnlyLocal {
            by_user: false,
            by_project: true,
        };
        let says = "allows only local models";
        let kept = made_up_choices_with_servers().kept_to(only_local);
        let kept = ModelPage::for_the_advisor(kept, BesideTheAdvisor::default());
        assert!(in_a_row(&kept).contains(says));
        let all = page_for_the_advisor(made_up_choices_with_servers(), None);
        assert!(!in_a_row(&all).contains(says));
        let none = ModelChoices {
            providers: Vec::new(),
            used: Vec::new(),
            ..made_up_choices()
        };
        let none = ModelPage::for_the_advisor(none, BesideTheAdvisor::default());
        assert!(
            in_a_row(&none).contains("OPENAI_API_KEY"),
            "{}",
            in_a_row(&none)
        );
    }

    #[test]
    fn the_advisors_page_has_no_key_for_one_session_and_goes_back_where_it_came_from() {
        let page = page_for_the_advisor(made_up_choices_with_keys_to_add(), None);
        let keys = page.keys("return", false).into_iter();
        let keys: Vec<_> = keys
            .map(|hint| format!("{} {}", hint.key, hint.does))
            .collect();
        assert_eq!(keys[0], "return make it the advisor");
        for key in ["s ", "e ", "k "] {
            assert!(!keys.iter().any(|it| it.starts_with(key)), "{keys:?}");
        }
        assert_eq!(page.escape(), "go back");
        assert!(shown(&page).contains("Add an API key"));
    }

    #[test]
    fn no_model_that_halter_runs_or_asks_about_each_time_can_advise() {
        let mut choices = made_up_choices_with_servers();
        let mut own = choices.used[1].clone();
        own.profile.model.id = "example-own".to_owned();
        own.profile.model.provider = Provider::Local;
        choices.used.push(own);
        choices.downloads = Some(made_up_downloads());
        let named = Some(choices.used.last().unwrap().profile.model.clone());
        let page = page_for_the_advisor(choices, named);
        assert!(!top_list(&page).contains(&"example-own"));
        assert!(page.downloads().is_none());
        let of_each = page.choices.providers.iter().flat_map(|it| &it.models);
        let cloud = of_each.filter(|it| it.profile.model.id == "example-cloud:397b");
        let cannot: Vec<_> = cloud.map(ModelChoice::cannot).collect();
        assert_eq!(cannot, [Some(WhyNot::NoAdvisor)]);
    }

    #[test]
    fn a_yes_to_a_server_for_the_advisor_is_not_one_for_whole_conversations() {
        let mut page = page_for_the_advisor(made_up_choices_with_servers(), None);
        press(&mut page, &[Char('/')]);
        write(&mut page, "example-coder:35b");
        assert_eq!(page.take_key(Enter), Asked::Nothing);
        let words = in_a_row(&page);
        assert!(
            words.contains("Let a model in Ollama on this Mac advise?"),
            "{words}"
        );
        assert!(words.contains("each time the model asks"), "{words}");
        assert!(!words.contains("remembers your yes"), "{words}");
        page.drawn_at(at(0), true);
        let Asked::Use(picked) = page.take_key(Char('y')) else {
            panic!("a yes uses the model");
        };
        assert_eq!(picked.agreed, None);
    }

    #[test]
    fn a_listed_model_gets_the_advisors_key_before_the_sessions() {
        let choices = made_up_choices();
        let mut session = choices.used[0].profile.model.clone();
        session.api_key_env = None;
        session.key = Some("work".to_owned());
        let mut advisor = session.clone();
        advisor.key = Some("advice".to_owned());
        let mut listed = choices.used[0].clone();
        listed.inherits_key = true;
        listed.profile.model.key = None;
        listed.profile.model.api_key_env = None;
        for (advisor, key) in [(None, "work"), (Some(advisor), "advice")] {
            let beside = BesideTheAdvisor {
                session: Some(session.clone()),
                advisor,
            };
            let page = ModelPage::for_the_advisor(choices.clone(), beside);
            assert_eq!(page.selector_for(&listed).key.as_deref(), Some(key));
        }
    }
}
