//! The part of the model page where the user finds an open model to download.

use halter_models::{Fit, FoundModels, HubError, KnownPublisher, ModelLink, ModelPage, SearchText};
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;

use crate::hub_work::{DownloadAsk, HubAnswer, HubAsk, Loading, Step};
use crate::open_models::{DownloadsHere, NoOffer, Wanted, best_version, short_name, uploader};
use crate::page_lines::size_words;
use crate::ui::columns::{Column, Value};
use crate::ui::download_words::{how_far, progress_words, whole_size};
use crate::ui::key_hints::KeyHint;
use crate::ui::model_page::offer_page::{self, OfferPage};
use crate::ui::model_page::{Asked, Drawn, column, cursor};
use crate::ui::theme::Theme;

/// A model that Halter was measured with.
struct Tested {
    name: &'static str,
    made_by: &'static str,
    /// The repository to download it from, and the version there.
    repository: &'static str,
    quantization: &'static str,
    /// The size of that version, and about how much memory it takes, in bytes.
    download: u64,
    memory: u64,
    /// How often it passed, from the notes under `experiments/`.
    passed: &'static str,
}

const TESTED: [Tested; 2] = [
    Tested {
        name: "Qwen4-35B-A3B",
        made_by: "Qwen",
        repository: "ggml-org/Qwen4-35B-A3B-GGUF",
        quantization: "Q4_K_M",
        download: 36_100_000_000,
        memory: 24_000_000_000,
        passed: "52% on 67 tasks",
    },
    Tested {
        name: "Muse-Glimmer-1.5-30B",
        made_by: "Meta",
        repository: "meta-models/Muse-Glimmer-1.5-30B-GGUF",
        quantization: "Q4_K",
        download: 15_700_000_000,
        memory: 18_000_000_000,
        passed: "75% on 4 tasks (6 of 8 tries)",
    },
];

/// What stands around the page: this machine, and the download that runs.
#[derive(Clone, Copy)]
pub(super) struct Around<'a> {
    pub(super) here: &'a DownloadsHere,
    pub(super) loading: Option<&'a Loading>,
}

/// The models to download, and where the user is among them.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct GetModel {
    /// The row that the keys act on: a download that has not ended, or a model below those.
    chosen: usize,
    search: Option<HubSearch>,
    /// What there is to know of one model, which stands in place of the lists.
    offer: Option<OfferPage>,
    /// What Hugging Face was asked and has not answered.
    waits: Option<Waits>,
    /// What went wrong last, a sentence.
    problem: Option<String>,
}

/// What the page waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Waits {
    /// What a search for these words finds.
    Search(String),
    /// What there is to know of the model with this name.
    Look(String),
}

/// A search on Hugging Face.
#[derive(Debug, Clone, PartialEq, Default)]
struct HubSearch {
    typed: String,
    found: Option<Found>,
    chosen: usize,
}

/// What the search for some words found.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    words: String,
    /// The models, those of publishers that Halter knows first.
    models: Vec<ModelPage>,
    /// How many of them those are.
    known: usize,
    other_tasks: usize,
    unread: usize,
}

/// A row of the first list.
enum Row<'a> {
    Loading(&'a Loading),
    Unfinished(usize),
    Tested(&'static Tested),
}

impl<'a> Around<'a> {
    /// The rows of the first list.
    fn rows(self) -> Vec<Row<'a>> {
        let runs = |sha256: Option<&str>| {
            self.loading
                .is_some_and(|loading| Some(loading.file_sha256.as_str()) == sha256)
        };
        let unfinished = self.here.unfinished.iter().enumerate();
        let unfinished = unfinished
            .filter(|(_, (model, _))| !runs(model.file_sha256()))
            .map(|(index, _)| Row::Unfinished(index));
        let loading = self.loading.map(Row::Loading).into_iter();
        let tested = TESTED.iter().map(Row::Tested);
        loading.chain(unfinished).chain(tested).collect()
    }
}

impl GetModel {
    /// Takes a key press. `Asked::Close` closes this part and not the whole page.
    pub(super) fn take_key(&mut self, code: KeyCode, around: Around) -> Asked {
        if let Some(offer) = &mut self.offer {
            return match offer.take_key(code, around) {
                offer_page::Asked::Nothing => Asked::Nothing,
                offer_page::Asked::Back => {
                    self.offer = None;
                    Asked::Nothing
                }
                offer_page::Asked::Download => match self.offer.take() {
                    Some(OfferPage::Offer(offer)) => {
                        self.search = None;
                        self.chosen = 0;
                        Asked::Download(DownloadAsk::Begin(offer.of))
                    }
                    Some(OfferPage::Refused(_)) | None => Asked::Nothing,
                },
                offer_page::Asked::Version(page, version) => {
                    self.waits = Some(Waits::Look(short_name(&page.id).to_owned()));
                    self.offer = None;
                    Asked::Hub(HubAsk::LookAt(page, version, around.here.machine))
                }
                offer_page::Asked::Search(words) => {
                    self.offer = None;
                    self.search = Some(HubSearch {
                        typed: words.clone(),
                        ..HubSearch::default()
                    });
                    self.waits = Some(Waits::Search(words.clone()));
                    Asked::Hub(HubAsk::Search(words))
                }
            };
        }
        self.problem = None;
        if code == KeyCode::Esc && self.waits.take().is_some() {
            return Asked::Nothing;
        }
        if self.search.is_some() {
            return self.key_in_search(code, around);
        }
        let rows = around.rows();
        match code {
            KeyCode::Esc | KeyCode::Char('q') => return Asked::Close,
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => self.chosen = (self.chosen + 1).min(rows.len().saturating_sub(1)),
            KeyCode::Char('/') => {
                self.search = Some(HubSearch::default());
                self.waits = None;
            }
            KeyCode::Char('x') if matches!(rows.get(self.chosen), Some(Row::Loading(_))) => {
                return Asked::Download(DownloadAsk::Stop);
            }
            KeyCode::Enter => match rows.get(self.chosen) {
                Some(Row::Unfinished(index)) if around.loading.is_none() => {
                    let (model, _) = &around.here.unfinished[*index];
                    return Asked::Download(DownloadAsk::GoOn(Box::new(model.clone())));
                }
                Some(Row::Tested(tested)) => {
                    let wanted = Wanted::Quantization(tested.quantization);
                    return self.look(ModelLink::named(tested.repository), wanted, around);
                }
                Some(Row::Loading(_) | Row::Unfinished(_)) | None => {}
            },
            _ => {}
        }
        Asked::Nothing
    }

    fn key_in_search(&mut self, code: KeyCode, around: Around) -> Asked {
        let Some(search) = &mut self.search else {
            return Asked::Nothing;
        };
        let last = search.models().len().saturating_sub(1);
        match code {
            KeyCode::Esc if search.typed.is_empty() => self.search = None,
            KeyCode::Esc => *search = HubSearch::default(),
            KeyCode::Up => search.chosen = search.chosen.saturating_sub(1),
            KeyCode::Down => search.chosen = (search.chosen + 1).min(last),
            KeyCode::Backspace => {
                search.typed.pop();
            }
            KeyCode::Char(letter) => search.typed.push(letter),
            KeyCode::Enter if search.is_answered() => {
                let link = search.models().get(search.chosen);
                let link = link.and_then(|model| ModelLink::named(&model.id));
                return self.look(link, Wanted::LargestThatFits, around);
            }
            KeyCode::Enter => return self.find(around),
            _ => {}
        }
        Asked::Nothing
    }

    /// Searches for what is typed, or looks at the model whose link that is.
    fn find(&mut self, around: Around) -> Asked {
        let Some(search) = &self.search else {
            return Asked::Nothing;
        };
        match SearchText::of(&search.typed) {
            SearchText::Words(words) if words.is_empty() => Asked::Nothing,
            SearchText::Words(words) => {
                self.waits = Some(Waits::Search(words.clone()));
                Asked::Hub(HubAsk::Search(words))
            }
            SearchText::Link(link) => self.look(Some(link), Wanted::LargestThatFits, around),
            SearchText::OtherVersion => {
                self.problem = Some(
                    "This link leads to another version than the main one. Anybody can propose \
                     such a version, so Halter downloads none."
                        .to_owned(),
                );
                Asked::Nothing
            }
            SearchText::OtherLink => {
                self.problem = Some(
                    "This link leads to no model on Hugging Face. A model from another site can't \
                     be downloaded here."
                        .to_owned(),
                );
                Asked::Nothing
            }
        }
    }

    fn look(&mut self, link: Option<ModelLink>, wanted: Wanted, around: Around) -> Asked {
        let Some(link) = link else {
            return Asked::Nothing;
        };
        self.waits = Some(Waits::Look(link.name().to_owned()));
        Asked::Hub(HubAsk::Look(link, wanted, around.here.machine))
    }

    /// Takes pasted text into the search, which it opens from the first list. A name or a link is
    /// one line.
    pub(super) fn take_paste(&mut self, text: &str) {
        if self.offer.is_none() {
            let search = self.search.get_or_insert_default();
            search
                .typed
                .push_str(text.lines().next().unwrap_or("").trim());
            self.problem = None;
        }
    }

    /// Says what went wrong with a download. Returns the words when all of the page is about another
    /// model.
    pub(super) fn say(&mut self, problem: String) -> Option<String> {
        if self.offer.is_some() {
            return Some(problem);
        }
        self.problem = Some(problem);
        None
    }

    /// Whether the page takes a key pressed at `now`: the one that begins a download waits until
    /// what it downloads has been in sight a moment.
    pub(super) fn takes_key_at(&self, code: KeyCode, now: Timestamp) -> bool {
        let offer = self.offer.as_ref();
        offer.is_none_or(|offer| offer.takes_key_at(code, now))
    }

    /// Whether the page still waits for what Hugging Face was asked.
    pub(super) fn waits(&self) -> bool {
        self.waits.is_some()
    }

    /// Whether the first list is shown, where a model that came is worth going away for.
    pub(super) fn is_at_the_start(&self) -> bool {
        self.search.is_none() && self.offer.is_none() && self.waits.is_none()
    }

    /// Takes in the answer that the page waits for.
    pub(super) fn take_answer(&mut self, answer: HubAnswer) {
        let waits = self.waits.take();
        match answer {
            HubAnswer::Found(Ok(found)) => {
                if let (Some(search), Some(Waits::Search(words))) = (&mut self.search, waits) {
                    search.chosen = 0;
                    search.found = Some(Found::of(words, found));
                }
            }
            HubAnswer::Found(Err(why)) | HubAnswer::Looked(Err(NoOffer::Site(why))) => {
                self.problem = Some(site_problem(&why));
            }
            HubAnswer::Looked(Err(why)) => self.offer = Some(OfferPage::Refused(why)),
            HubAnswer::Looked(Ok(offer)) => self.offer = Some(OfferPage::new(offer)),
        }
    }

    pub(super) fn keys(&self, send: &str, narrow: bool, around: Around) -> Vec<KeyHint> {
        if let Some(offer) = &self.offer {
            return offer.keys(send, narrow, around);
        }
        if self.waits.is_some() {
            return Vec::new();
        }
        let looks = if narrow {
            "look at it"
        } else {
            "look at this model before downloading"
        };
        if let Some(search) = &self.search {
            return match (search.is_answered(), search.models()) {
                (false, _) if search.typed.trim().is_empty() => Vec::new(),
                (false, _) => vec![KeyHint::new(send, "search")],
                (true, []) => Vec::new(),
                (true, _) => vec![KeyHint::new(send, looks)],
            };
        }
        let mut keys = Vec::new();
        match around.rows().get(self.chosen) {
            Some(Row::Loading(loading)) => {
                let stops = match loading.step {
                    Step::Download(_) => "stop the download",
                    Step::Test => "stop the test",
                };
                keys.push(KeyHint::new("x", stops));
            }
            Some(Row::Unfinished(_)) if around.loading.is_none() => {
                keys.push(KeyHint::new(send, "go on with the download"));
            }
            Some(Row::Tested(_)) => keys.push(KeyHint::new(send, looks)),
            Some(Row::Unfinished(_)) | None => {}
        }
        keys.push(KeyHint::new(
            "/",
            if narrow {
                "search or paste a link"
            } else {
                "search Hugging Face, or paste a link"
            },
        ));
        keys
    }

    /// What the escape key does.
    pub(super) fn escape(&self) -> &'static str {
        match (&self.offer, &self.waits, &self.search) {
            (Some(offer), _, _) => offer.escape(),
            (None, Some(_), _) => "stop asking",
            (None, None, Some(search)) if !search.typed.is_empty() => "clear the search",
            (None, None, _) => "go back",
        }
    }

    /// Notes whether the end of a text that has to be read is in sight.
    pub(super) fn drawn_at(&mut self, now: Timestamp, whole_in_sight: bool) {
        if let Some(offer) = &mut self.offer {
            offer.drawn_at(now, whole_in_sight);
        }
    }

    pub(super) fn draw(&self, page: &mut Drawn, around: Around) {
        match (&self.offer, &self.search) {
            (Some(offer), _) => offer.draw(page, around),
            (None, Some(search)) => {
                search.draw(page, around, self.says());
            }
            (None, None) => self.draw_start(page, around),
        }
    }

    /// What Halter does now, or what went wrong.
    fn says(&self) -> Option<String> {
        match (&self.waits, &self.problem) {
            (Some(Waits::Search(_)), _) => Some("Halter asks Hugging Face.".to_owned()),
            (Some(Waits::Look(name)), _) => {
                Some(format!("Halter reads the page and the header of {name}."))
            }
            (None, problem) => problem.clone(),
        }
    }

    fn draw_start(&self, page: &mut Drawn, around: Around) {
        let theme = page.theme;
        page.title("Download an open model");
        page.sentence(&self.says().unwrap_or_else(|| what_fits(around.here)));
        let rows = around.rows();
        let tested_from = rows.len() - TESTED.len();
        if tested_from > 0 {
            page.gap(1);
            let begun: Vec<_> = rows[..tested_from]
                .iter()
                .map(|row| begun_row(row, around, theme))
                .collect();
            let columns = [column("Not finished", 0), column("Here", 1)];
            page.table(&columns, &begun, Some(self.chosen));
        }
        page.gap(if tested_from > 0 { 2 } else { 1 });
        let tested: Vec<_> = TESTED.iter().map(|it| tested_row(it, theme)).collect();
        let columns = [
            column("Tested with Halter", 0),
            column("Made by", 4),
            column("Download", 1),
            column("Memory", 2),
            column("Pass rate in Halter's tests", 3),
        ];
        page.table(&columns, &tested, self.chosen.checked_sub(tested_from));
        page.gap(1);
        page.sentence(
            "Those tests ran on hosted versions. These downloads are quantized, so they may score \
             a little lower.",
        );
        page.gap(2);
        page.title("Find another");
        page.sentence(
            "Press / to search Hugging Face, where NVIDIA, Meta, Qwen, Google, Mistral and others \
             publish their open models. You can also paste a link to a model or a GGUF file.",
        );
    }
}

/// How much room this machine has, and which of the tested models fit.
fn what_fits(here: &DownloadsHere) -> String {
    let fits = |tested: &&Tested| here.machine.fit(tested.memory) < Fit::TooBig;
    let fitting: Vec<_> = TESTED.iter().filter(fits).map(|it| it.name).collect();
    let fitting = match &fitting[..] {
        [] => "Neither of these models fits, so search for a smaller one.".to_owned(),
        [one] => format!("Of these models {one} fits."),
        _ => "Both of these models fit.".to_owned(),
    };
    let disk = here.free_bytes.map_or_else(String::new, |free| {
        format!(" and {} free disk space", whole_size(free))
    });
    let mut called = here.called.to_owned();
    if let Some(first) = called.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let gibibytes = (here.machine.memory_bytes + (1 << 29)) >> 30;
    format!("{called} has {gibibytes} GB of memory{disk}. {fitting}")
}

fn begun_row(row: &Row, around: Around, theme: &Theme) -> Vec<Value> {
    match row {
        Row::Loading(loading) => vec![
            (loading.id.clone(), theme.text),
            (progress_words(loading), theme.teal),
        ],
        Row::Unfinished(index) => {
            let (model, bytes) = &around.here.unfinished[*index];
            let total = model.files.iter().map(|file| file.bytes);
            let total = total.fold(0, u64::saturating_add);
            vec![
                (model.id.clone(), theme.text),
                (how_far(*bytes, total), theme.text),
            ]
        }
        Row::Tested(tested) => tested_row(tested, theme),
    }
}

fn tested_row(tested: &Tested, theme: &Theme) -> Vec<Value> {
    vec![
        (tested.name.to_owned(), theme.text),
        (tested.made_by.to_owned(), theme.text),
        (size_words(tested.download), theme.text),
        (format!("~{}", whole_size(tested.memory)), theme.text),
        (tested.passed.to_owned(), theme.text),
    ]
}

/// What the user is told when Hugging Face gave no answer of use.
fn site_problem(why: &HubError) -> String {
    match why {
        HubError::TooManyRequests => {
            "Hugging Face asks to wait before the next question. Try again in a few minutes."
                .to_owned()
        }
        HubError::NoSuchModel => format!("{why}."),
        _ => format!("{why}. Try again in a moment."),
    }
}

impl Found {
    fn of(words: String, found: FoundModels) -> Found {
        let is_known = |model: &ModelPage| KnownPublisher::of(&model.id).is_some();
        let (mut models, others): (Vec<_>, Vec<_>) = found.models.into_iter().partition(is_known);
        let known = models.len();
        models.extend(others);
        Found {
            words,
            models,
            known,
            other_tasks: found.other_tasks,
            unread: found.unread,
        }
    }

    /// How many models there are, and why some are missing.
    fn says(&self) -> String {
        let mut says = match self.models.len() {
            0 => format!(
                "Hugging Face has no GGUF model with {} in its name.",
                crate::ui::item_lines::plain(&self.words)
            ),
            _ => "A model that looks too big may still fit, since some keep a table on the disk. \
                  Its page says more."
                .to_owned(),
        };
        let models = |count: usize| if count == 1 { "model" } else { "models" };
        if self.other_tasks > 0 {
            let count = self.other_tasks;
            says = format!(
                "{says} {count} other {} for speech, search and the like {} hidden.",
                models(count),
                if count == 1 { "is" } else { "are" }
            );
        }
        if self.unread > 0 {
            let count = self.unread;
            says = format!("{says} {count} {} could not be read.", models(count));
        }
        says
    }
}

/// The columns of the models that a search found.
const COLUMNS: [Column; 5] = [
    column("Model", 0),
    column("Uploaded by", 1),
    column("Size", 2),
    column("Fits", 3),
    column("Downloads/month", 4),
];

impl HubSearch {
    fn words(&self) -> String {
        self.typed.trim().to_owned()
    }

    fn models(&self) -> &[ModelPage] {
        self.found.as_ref().map_or(&[], |found| &found.models)
    }

    /// Whether what was found is for the words as they stand now.
    fn is_answered(&self) -> bool {
        let found = self.found.as_ref();
        found.is_some_and(|found| found.words == self.words())
    }

    fn draw(&self, page: &mut Drawn, around: Around, says: Option<String>) {
        let theme = page.theme;
        page.title("Search Hugging Face");
        page.written(
            &self.typed,
            Some(cursor()),
            "Type a part of a name, or paste a link",
        );
        page.gap(1);
        if let Some(says) = says {
            page.sentence(&says);
            page.gap(1);
        }
        let Some(found) = &self.found else {
            page.sentence("Your search words go to Hugging Face, and nothing else does.");
            return;
        };
        let rows = found.models.iter().map(|it| found_row(it, around, theme));
        let rows: Vec<_> = rows.collect();
        // One table keeps the columns of both groups in line.
        let groups = [
            ("From uploaders Halter knows", 0..found.known),
            ("From other uploaders", found.known..rows.len()),
        ];
        page.grouped(&COLUMNS, &rows, &groups, self.chosen);
        if !found.models.is_empty() {
            page.gap(1);
        }
        page.sentence(&found.says());
    }
}

fn found_row(model: &ModelPage, around: Around, theme: &Theme) -> Vec<Value> {
    let machine = &around.here.machine;
    let version = best_version(&model.versions, machine).map(|index| &model.versions[index]);
    let (size, fits) = version.map_or_else(
        || (String::new(), (String::new(), theme.text)),
        |version| {
            let fits = match machine.fit_of_files(version.bytes()) {
                Fit::Fits => ("yes", theme.green),
                Fit::Tight => ("tight", theme.amber),
                Fit::Slow => ("slow", theme.amber),
                Fit::TooBig => ("looks too big", theme.quiet),
            };
            (size_words(version.bytes()), (fits.0.to_owned(), fits.1))
        },
    );
    let downloads = model.downloads.map(crate::ui::item_lines::token_count);
    vec![
        (short_name(&model.id).to_owned(), theme.text),
        (uploader(&model.id).to_owned(), theme.text),
        (size, theme.text),
        fits,
        (downloads.unwrap_or_default(), theme.text),
    ]
}

#[cfg(test)]
mod tests {
    use halter_core::model_list::ModelList;
    use halter_models::{KEPT_FREE, ModelFit};

    use super::*;
    use crate::hub_work::tests::made_up_loading;
    use crate::open_models::Offer;
    use crate::open_models::tests::{
        made_up_changed_offer, made_up_downloads, made_up_offer, made_up_search,
        made_up_unknown_offer,
    };
    use crate::ui::theme::DARK;
    use KeyCode::{Backspace, Char, Down, Enter, Esc, Up};

    /// The page on a machine where nothing is being downloaded.
    struct Shown {
        page: GetModel,
        here: DownloadsHere,
        loading: Option<Loading>,
    }

    impl Shown {
        fn new() -> Shown {
            Shown {
                page: GetModel::default(),
                here: made_up_downloads(),
                loading: None,
            }
        }

        fn with(offer: Offer) -> Shown {
            let mut shown = Shown::new();
            shown
                .page
                .take_answer(HubAnswer::Looked(Ok(Box::new(offer))));
            shown.page.drawn_at(now(), true);
            shown
        }

        fn press(&mut self, code: KeyCode) -> Asked {
            let around = Around {
                here: &self.here,
                loading: self.loading.as_ref(),
            };
            self.page.take_key(code, around)
        }

        fn write(&mut self, words: &str) {
            for letter in words.chars() {
                self.press(Char(letter));
            }
        }

        /// The names of the keys at the foot.
        fn keys(&self) -> Vec<String> {
            let around = Around {
                here: &self.here,
                loading: self.loading.as_ref(),
            };
            let keys = self.page.keys("return", false, around);
            keys.into_iter().map(|hint| hint.key.clone()).collect()
        }

        fn first_key_does(&self) -> String {
            let around = Around {
                here: &self.here,
                loading: self.loading.as_ref(),
            };
            self.page.keys("return", false, around)[0].does.clone()
        }

        /// The number of the page's first row that a window too low for it shows.
        fn top(&self) -> usize {
            let around = Around {
                here: &self.here,
                loading: self.loading.as_ref(),
            };
            let mut page = Drawn {
                lines: Vec::new(),
                chosen: 0..0,
                width: 100,
                theme: &DARK,
            };
            self.page.draw(&mut page, around);
            page.chosen.start
        }
    }

    fn now() -> Timestamp {
        Timestamp::from_second(1_798_034_700).unwrap()
    }

    fn begins(asked: &Asked) -> bool {
        matches!(asked, Asked::Download(DownloadAsk::Begin(_)))
    }

    #[test]
    fn a_tested_model_is_looked_at_in_the_version_that_was_named() {
        let mut shown = Shown::new();
        shown.press(Down);
        let asked = shown.press(Enter);
        let link = ModelLink::named("meta-models/Muse-Glimmer-1.5-30B-GGUF").unwrap();
        let machine = shown.here.machine;
        let wanted = Wanted::Quantization("Q4_K");
        assert_eq!(asked, Asked::Hub(HubAsk::Look(link, wanted, machine)));
        assert!(shown.page.waits());
        assert_eq!(shown.keys(), [""; 0]);
        // Escape stops the question and stays.
        assert_eq!(shown.press(Esc), Asked::Nothing);
        assert!(!shown.page.waits());
        assert_eq!(shown.press(Esc), Asked::Close);
    }

    #[test]
    fn a_search_shows_known_uploaders_first_and_looks_at_the_chosen_model() {
        let mut shown = Shown::new();
        shown.write("/coder");
        assert_eq!(
            shown.press(Enter),
            Asked::Hub(HubAsk::Search("coder".to_owned()))
        );
        // The answer is for the words that were sent.
        shown.write("s");
        shown
            .page
            .take_answer(HubAnswer::Found(Ok(made_up_search())));
        assert_eq!(
            shown.press(Enter),
            Asked::Hub(HubAsk::Search("coders".to_owned()))
        );
        shown
            .page
            .take_answer(HubAnswer::Found(Ok(made_up_search())));
        shown.press(Down);
        shown.press(Down);
        shown.press(Down);
        shown.press(Up);
        let link = ModelLink::named("Qwen/Example-Coder-30B-GGUF").unwrap();
        let machine = shown.here.machine;
        let looks = Asked::Hub(HubAsk::Look(link, Wanted::LargestThatFits, machine));
        assert_eq!(shown.press(Enter), looks);
    }

    #[test]
    fn a_pasted_link_leads_to_its_model_and_another_link_is_explained() {
        let mut shown = Shown::new();
        shown
            .page
            .take_paste(" https://huggingface.co/example-lab/example-8b-GGUF\nmore");
        let link = ModelLink::named("example-lab/example-8b-GGUF").unwrap();
        let machine = shown.here.machine;
        let looks = Asked::Hub(HubAsk::Look(link, Wanted::LargestThatFits, machine));
        assert_eq!(shown.press(Enter), looks);
        shown.press(Esc);
        shown.press(Esc);
        assert_eq!(shown.press(Enter), Asked::Nothing);

        for (link, why) in [
            ("https://example.com/model", "leads to no model"),
            (
                "https://huggingface.co/a/b/tree/other",
                "another version than the main one",
            ),
        ] {
            shown.press(Esc);
            shown.page.take_paste(link);
            assert_eq!(shown.press(Enter), Asked::Nothing);
            assert!(shown.page.says().unwrap().contains(why), "{link}");
        }
    }

    #[test]
    fn a_model_is_downloaded_only_once_the_end_of_its_page_was_in_sight() {
        let mut shown = Shown::with(made_up_offer());
        shown.page.drawn_at(now(), false);
        assert_eq!(shown.press(Enter), Asked::Nothing);
        assert_eq!(shown.keys(), ["↓", "z"]);
        shown.page.drawn_at(now(), true);
        assert_eq!(shown.keys(), ["return", "z"]);
        assert!(begins(&shown.press(Enter)));
        assert!(shown.page.is_at_the_start());
    }

    #[test]
    fn a_key_begins_a_download_only_once_its_page_was_in_sight_a_moment() {
        let after = |milliseconds| now() + jiff::SignedDuration::from_millis(milliseconds);
        let mut shown = Shown::with(made_up_offer());
        assert!(!shown.page.takes_key_at(Enter, after(499)));
        assert!(shown.page.takes_key_at(Esc, after(0)));
        assert!(shown.page.takes_key_at(Down, after(0)));
        assert!(shown.page.takes_key_at(Enter, after(500)));
        // A later draw begins no new wait.
        shown.page.drawn_at(after(400), true);
        assert!(shown.page.takes_key_at(Enter, after(500)));
        // What comes in sight again waits again.
        shown.page.drawn_at(after(600), false);
        shown.page.drawn_at(after(700), true);
        assert!(!shown.page.takes_key_at(Char('d'), after(1_199)));
        assert!(shown.page.takes_key_at(Char('d'), after(1_200)));
    }

    #[test]
    fn a_template_that_halter_does_not_know_is_shown_before_the_download() {
        for offer in [made_up_changed_offer(), made_up_unknown_offer()] {
            let mut shown = Shown::with(offer);
            assert_eq!(shown.first_key_does(), "see its chat template first");
            assert_eq!(shown.press(Enter), Asked::Nothing);
            for key in [Char('d'), Enter] {
                assert_eq!(shown.press(key), Asked::Nothing, "before its end was seen");
            }
            assert_eq!(shown.keys(), ["↓"]);
            shown.page.drawn_at(now(), true);
            assert_eq!(shown.press(Enter), Asked::Nothing);
            assert_eq!(shown.keys(), ["d"]);
            // Escape goes back to the facts, and what was seen counts anew.
            shown.press(Esc);
            shown.page.drawn_at(now(), true);
            shown.press(Enter);
            assert_eq!(shown.press(Char('d')), Asked::Nothing);
            shown.page.drawn_at(now(), true);
            assert!(begins(&shown.press(Char('d'))));
        }
    }

    #[test]
    fn nothing_is_downloaded_that_has_no_room() {
        let too_big = Offer {
            fit: ModelFit {
                fit: Fit::TooBig,
                ..made_up_offer().fit
            },
            ..made_up_offer()
        };
        let mut shown = Shown::with(too_big);
        assert_eq!(shown.press(Enter), Asked::Nothing);
        assert_eq!(shown.keys(), ["z"]);

        let mut shown = Shown::with(made_up_offer());
        let needs = made_up_offer().files().bytes() + KEPT_FREE;
        shown.here.free_bytes = Some(needs - 1);
        assert_eq!(shown.press(Enter), Asked::Nothing);
        shown.here.free_bytes = Some(needs);
        assert!(begins(&shown.press(Enter)));

        // A part of it can be here already.
        let mut shown = Shown::with(made_up_offer());
        shown.here.free_bytes = Some(0);
        let begun = made_up_offer().to_get(&ModelList::default());
        shown.here.unfinished = vec![(begun, 1)];
        assert!(begins(&shown.press(Enter)));

        let mut shown = Shown::with(made_up_offer());
        shown.loading = Some(made_up_loading());
        assert_eq!(shown.press(Enter), Asked::Nothing);
    }

    #[test]
    fn another_version_is_looked_at_when_it_is_chosen() {
        let mut shown = Shown::with(made_up_offer());
        shown.press(Char('z'));
        // The one it is about needs no other look.
        assert_eq!(shown.press(Enter), Asked::Nothing);
        shown.press(Char('z'));
        for key in [Down, Down, Down] {
            shown.press(key);
        }
        let page = Box::new(made_up_offer().page);
        let machine = shown.here.machine;
        assert_eq!(
            shown.press(Enter),
            Asked::Hub(HubAsk::LookAt(page, 2, machine))
        );
        assert!(shown.page.waits());

        let mut only_one = made_up_offer();
        only_one.page.versions.truncate(2);
        only_one.page.versions.remove(0);
        only_one.version = 0;
        assert_eq!(Shown::with(only_one).keys(), ["return"]);
    }

    #[test]
    fn a_refused_model_leads_to_a_search_for_the_original() {
        let mut shown = Shown::new();
        shown.page.take_answer(HubAnswer::Looked(Err(NoOffer::File {
            id: "someone/copy-GGUF".to_owned(),
            made_from: Some("Qwen/Example-8B".to_owned()),
            problem: halter_models::ModelFileError::WordsInMark,
        })));
        assert_eq!(
            shown.press(Enter),
            Asked::Hub(HubAsk::Search("Example-8B".to_owned()))
        );
        shown
            .page
            .take_answer(HubAnswer::Found(Ok(made_up_search())));
        assert_eq!(shown.keys(), ["return"]);
    }

    #[test]
    fn a_download_that_has_not_ended_is_gone_on_with_or_stopped() {
        let model = made_up_offer().to_get(&ModelList::default());
        let mut shown = Shown::new();
        shown.here.unfinished = vec![(model.clone(), 5)];
        assert_eq!(
            shown.press(Enter),
            Asked::Download(DownloadAsk::GoOn(Box::new(model)))
        );
        assert_eq!(shown.press(Char('x')), Asked::Nothing);
        // The one that runs is listed once, by its progress.
        shown.loading = Some(made_up_loading());
        assert_eq!(shown.press(Enter), Asked::Nothing);
        assert_eq!(shown.keys(), ["x", "/"]);
        assert_eq!(shown.press(Char('x')), Asked::Download(DownloadAsk::Stop));
        shown.press(Down);
        assert!(matches!(shown.press(Enter), Asked::Hub(HubAsk::Look(..))));
    }

    #[test]
    fn an_unanswered_question_is_explained_where_the_user_is() {
        let mut shown = Shown::new();
        shown.press(Enter);
        let refused = NoOffer::Site(HubError::Unreachable);
        shown.page.take_answer(HubAnswer::Looked(Err(refused)));
        assert_eq!(
            shown.page.says().unwrap(),
            "Hugging Face could not be reached. Try again in a moment."
        );
        assert!(shown.page.is_at_the_start());
        shown.press(Down);
        assert_eq!(shown.page.says(), None);
    }

    #[test]
    fn the_arrows_move_among_the_models() {
        let mut shown = Shown::new();
        for key in [Down, Down, Up] {
            shown.press(key);
        }
        let Asked::Hub(HubAsk::Look(link, ..)) = shown.press(Enter) else {
            panic!("return looks at a model");
        };
        assert_eq!(link.name(), "Qwen4-35B-A3B-GGUF");
    }

    #[test]
    fn a_second_download_waits_for_the_first() {
        let mut other = made_up_offer().to_get(&ModelList::default());
        other.files[0].sha256 = "cd".repeat(32);
        let mut shown = Shown::new();
        shown.here.unfinished = vec![(other, 5)];
        shown.loading = Some(made_up_loading());
        shown.press(Down);
        assert_eq!(shown.press(Enter), Asked::Nothing);
        assert_eq!(shown.keys(), ["/"]);
    }

    #[test]
    fn a_search_is_corrected_cleared_and_left() {
        let mut shown = Shown::new();
        shown.write("/  ");
        assert_eq!(shown.keys(), [""; 0]);
        shown.write("coders");
        shown.press(Backspace);
        assert_eq!(shown.keys(), ["return"]);
        let words = "coder".to_owned();
        assert_eq!(shown.press(Enter), Asked::Hub(HubAsk::Search(words)));
        shown.press(Esc);
        assert_eq!(shown.page.escape(), "clear the search");
        shown.press(Esc);
        assert_eq!(shown.page.escape(), "go back");
        assert_eq!(shown.press(Esc), Asked::Nothing);
        assert_eq!(shown.press(Esc), Asked::Close);
    }

    #[test]
    fn the_first_sentence_says_what_this_machine_has_room_for() {
        let with = |mebibytes: u64| {
            let mut here = made_up_downloads();
            here.machine.memory_bytes = mebibytes << 20;
            what_fits(&here)
        };
        // Most machines keep a little of their memory for themselves.
        let small = with(16 * 1024 - 300);
        assert!(small.starts_with("This Mac has 16 GB of memory"), "{small}");
        assert!(small.contains("Neither of these models fits"), "{small}");
        let middle = with(28 * 1024);
        let one = "Of these models Muse-Glimmer-1.5-30B fits.";
        assert!(middle.contains(one), "{middle}");
        let large = with(48 * 1024);
        assert!(large.contains("Both of these models fit."), "{large}");
    }

    #[test]
    fn a_problem_of_the_site_says_whether_to_try_again() {
        let busy = site_problem(&HubError::TooManyRequests);
        assert!(busy.ends_with("Try again in a few minutes."), "{busy}");
        let missing = site_problem(&HubError::NoSuchModel);
        assert!(!missing.contains("again"), "{missing}");
    }

    #[test]
    fn a_search_says_what_it_left_out() {
        let says = |found| Found::of("coder".to_owned(), found).says();
        let nothing = says(FoundModels {
            models: Vec::new(),
            other_tasks: 0,
            unread: 0,
        });
        let none = "Hugging Face has no GGUF model with coder in its name.";
        assert_eq!(nothing, none);
        let some = says(made_up_search());
        assert!(some.contains("2 other models for speech"), "{some}");
        assert!(some.ends_with("1 model could not be read."), "{some}");
    }

    #[test]
    fn a_page_longer_than_the_window_moves_until_its_end_is_in_sight() {
        let mut shown = Shown::with(made_up_offer());
        shown.press(Down);
        assert_eq!(shown.top(), 0);
        shown.page.drawn_at(now(), false);
        for key in [Down, Down, Down, Up] {
            shown.press(key);
        }
        assert_eq!(shown.top(), 2);
    }

    #[test]
    fn escape_leads_from_a_model_back_to_the_list() {
        let refused = NoOffer::NoModelFile("someone/example".to_owned());
        for answer in [Ok(Box::new(made_up_offer())), Err(refused)] {
            let mut shown = Shown::new();
            shown.page.take_answer(HubAnswer::Looked(answer));
            assert!(!shown.page.is_at_the_start());
            assert_eq!(shown.press(Esc), Asked::Nothing);
            assert!(shown.page.is_at_the_start());
        }
    }

    #[test]
    fn a_smaller_version_is_chosen_with_the_arrows_at_once() {
        let mut shown = Shown::with(made_up_offer());
        shown.press(Char('z'));
        assert!(shown.page.takes_key_at(Enter, now()));
        shown.press(Up);
        assert!(matches!(
            shown.press(Enter),
            Asked::Hub(HubAsk::LookAt(_, 0, _))
        ));

        let mut only_one = made_up_offer();
        only_one.page.versions.truncate(1);
        only_one.version = 0;
        let mut shown = Shown::with(only_one);
        shown.press(Char('z'));
        assert_eq!(shown.page.escape(), "go back without downloading");
    }
}
