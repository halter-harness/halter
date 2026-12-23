//! The page where the user picks the model that the session goes on with.

use std::ops::Range;

use halter_core::profile::{Prices, Profile};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::model_choices::{
    KeyPlace, LastUsed, ModelChoice, ModelChoices, ProviderChoice, is_one_model,
};
use crate::ui::columns::{Column, Value, laid_out};
use crate::ui::item_lines::{MARGIN, TEXT_START, pieces, plain, token_count, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::note_words::day_of;
use crate::ui::theme::{Theme, marks};

/// Why a model that a provider has may be missing here.
const HIDDEN: &str = "Models without tool calling are hidden, because Halter needs it.";

/// What the page says of a change of effort alone.
const EFFORT_COSTS: &str = "Another reasoning effort can empty the prompt cache, and then the \
                            next request costs more.";

/// The models to choose from, and the row the user is on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelPage {
    /// The profile that the session goes by.
    now: Profile,
    choices: ModelChoices,
    /// The row the keys act on: a model used before, or a provider below those.
    chosen: usize,
    /// The list that is searched, when one is.
    search: Option<Search>,
}

/// A list of models with what the user typed to make it shorter.
#[derive(Debug, Clone, PartialEq)]
struct Search {
    /// What the page is called.
    title: String,
    /// Whether the models are of more than one provider.
    of_all: bool,
    models: Vec<ModelChoice>,
    typed: String,
    /// The places in `models` of those that match.
    found: Vec<usize>,
    /// The place in `found` that the keys act on.
    chosen: usize,
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// To close the page.
    Close,
    /// To go on with this model.
    Use(Box<Profile>),
}

/// What typing a model's name after the command comes to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Named {
    /// One model alone has that name, or that in its name.
    One(Box<Profile>),
    /// None or several have, and this page shows them.
    Page(Box<ModelPage>),
}

impl ModelPage {
    /// The page for a session that goes by the profile `now`, on the row of its model.
    pub(crate) fn new(now: Profile, choices: ModelChoices) -> ModelPage {
        ModelPage {
            now,
            choices,
            chosen: 0,
            search: None,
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
            return Named::One(Box::new(one.profile.clone()));
        }
        self.search_all();
        if let Some(search) = &mut self.search {
            name.clone_into(&mut search.typed);
            search.look();
        }
        Named::Page(Box::new(self))
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        if self.search.is_some() {
            return self.key_in_search(code);
        }
        let rows = self.choices.used.len() + self.choices.providers.len();
        match code {
            KeyCode::Esc | KeyCode::Char('q') => return Asked::Close,
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => self.chosen = (self.chosen + 1).min(rows.saturating_sub(1)),
            KeyCode::Left => self.step_effort(-1),
            KeyCode::Right => self.step_effort(1),
            KeyCode::Char('/') => self.search_all(),
            KeyCode::Enter => match self.choices.used.get(self.chosen) {
                Some(choice) => return Asked::Use(Box::new(choice.profile.clone())),
                None => self.open_provider(),
            },
            _ => {}
        }
        Asked::Nothing
    }

    fn key_in_search(&mut self, code: KeyCode) -> Asked {
        let Some(search) = &mut self.search else {
            return Asked::Nothing;
        };
        let last = search.found.len().saturating_sub(1);
        match code {
            KeyCode::Esc if search.typed.is_empty() => self.search = None,
            KeyCode::Esc => {
                search.typed.clear();
                search.look();
            }
            KeyCode::Up => search.chosen = search.chosen.saturating_sub(1),
            KeyCode::Down => search.chosen = (search.chosen + 1).min(last),
            KeyCode::Left => self.step_effort(-1),
            KeyCode::Right => self.step_effort(1),
            KeyCode::Backspace => {
                search.typed.pop();
                search.look();
            }
            KeyCode::Char(letter) => {
                search.typed.push(letter);
                search.look();
            }
            KeyCode::Enter => {
                if let Some(choice) = self.on() {
                    return Asked::Use(Box::new(choice.profile.clone()));
                }
            }
            _ => {}
        }
        Asked::Nothing
    }

    /// Takes pasted text into a search. A model's name is one line.
    pub(crate) fn take_paste(&mut self, text: &str) {
        if let Some(search) = &mut self.search {
            search
                .typed
                .push_str(text.lines().next().unwrap_or("").trim());
            search.look();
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
        self.search = Some(Search::new("All models".to_owned(), true, models));
    }

    fn open_provider(&mut self) {
        let index = self.chosen.checked_sub(self.choices.used.len());
        if let Some(provider) = index.and_then(|index| self.choices.providers.get(index)) {
            let title = format!("Models from {}", provider.name);
            self.search = Some(Search::new(title, false, provider.models.clone()));
        }
    }

    /// The keys that act on the page now, each with what it does, in fewer words where the window
    /// is `narrow`.
    pub(crate) fn keys(&self, send: &str, narrow: bool) -> Vec<KeyHint> {
        let mut keys = Vec::new();
        let on = self.on();
        if on.is_some() {
            let uses = if narrow {
                "use this model"
            } else {
                "use this model in this session"
            };
            keys.push(KeyHint::new(send, uses));
        } else if self.search.is_none() {
            keys.push(KeyHint::new(send, "see its models"));
        }
        if on.is_some_and(|choice| !choice.efforts.is_empty()) {
            let changes = if narrow {
                "change the effort"
            } else {
                "change the reasoning effort"
            };
            keys.push(KeyHint::new("← →", changes));
        }
        if self.search.is_none() {
            keys.push(KeyHint::new("/", "search all models"));
        }
        keys
    }

    /// What the escape key does.
    pub(crate) fn escape(&self) -> &'static str {
        match &self.search {
            Some(search) if !search.typed.is_empty() => "clear the search",
            Some(_) => "go back",
            None => "close",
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
        match &self.search {
            Some(search) => search.draw(&mut page),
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

    fn draw_list(&self, now: Timestamp, time_zone: &TimeZone, page: &mut Drawn) {
        let theme = page.theme;
        page.title("Choose a model");
        let mut says = format!("This session uses {}.", plain(&self.now.model.id));
        if self.on().is_some_and(|choice| {
            is_one_model(&choice.profile.model, &self.now.model)
                && choice.profile.model.effort != self.now.model.effort
        }) {
            says = format!("{says} {EFFORT_COSTS}");
        }
        page.sentence(&says);
        page.gap(1);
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
        page.table(&columns, &rows, Some(self.chosen));
        if !self.choices.providers.is_empty() {
            page.gap(2);
            let rows: Vec<Vec<Value>> = self
                .choices
                .providers
                .iter()
                .map(|provider| provider_row(provider, theme))
                .collect();
            let columns = [
                column("Provider", 0),
                column("Models", 1),
                column("API key", 2),
            ];
            let chosen = self.chosen.checked_sub(self.choices.used.len());
            page.table(&columns, &rows, chosen);
        }
    }
}

impl Search {
    fn new(title: String, of_all: bool, models: Vec<ModelChoice>) -> Search {
        let mut search = Search {
            title,
            of_all,
            models,
            typed: String::new(),
            found: Vec::new(),
            chosen: 0,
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
    fn draw(&self, page: &mut Drawn) {
        let theme = page.theme;
        page.title(&self.title);
        page.written(&self.typed);
        page.gap(1);
        let rows: Vec<Vec<Value>> = self
            .found
            .iter()
            .filter_map(|index| self.models.get(*index))
            .enumerate()
            .map(|(index, choice)| {
                let mut row = model_row(choice, index == self.chosen, theme);
                if !self.of_all {
                    row.remove(1);
                }
                row
            })
            .collect();
        let mut columns = vec![MODEL, RUNS_ON, EFFORT, INPUT, OUTPUT, CONTEXT];
        if !self.of_all {
            columns.remove(1);
        }
        if !rows.is_empty() {
            page.table(&columns, &rows, Some(self.chosen));
            page.gap(1);
        }
        let count = match rows.len() {
            0 => "No model matches.".to_owned(),
            1 => "1 model matches.".to_owned(),
            count => format!("{count} models match."),
        };
        page.sentence(&format!("{count} {HIDDEN}"));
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
            choice.window_tokens.map_or_else(String::new, token_count),
            theme.text,
        ),
    ]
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

fn provider_row(provider: &ProviderChoice, theme: &Theme) -> Vec<Value> {
    let key = match &provider.key {
        KeyPlace::Variable(name) => (*name).to_owned(),
        KeyPlace::Stored(_) => "saved by Halter".to_owned(),
    };
    vec![
        (provider.name.to_owned(), theme.text),
        (provider.models.len().to_string(), theme.text),
        (key, theme.quiet),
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

impl Drawn<'_> {
    fn room(&self) -> usize {
        self.width.saturating_sub(TEXT_START + MARGIN).max(1)
    }

    fn gap(&mut self, rows: usize) {
        self.lines.resize(self.lines.len() + rows, Line::default());
    }

    /// The page's title with an empty row under it.
    fn title(&mut self, words: &str) {
        self.lines.push(Line::from(vec![
            Span::raw(" ".repeat(TEXT_START)),
            Span::styled(words.to_owned(), Style::new().add_modifier(Modifier::BOLD)),
        ]));
        self.gap(1);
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

    /// The row where the user types what to search for.
    fn written(&mut self, typed: &str) {
        let theme = self.theme;
        let mut spans = vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(marks::BAR, Style::new().fg(theme.green)),
            Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
        ];
        let cursor = Span::styled(" ", Style::new().add_modifier(Modifier::REVERSED));
        if typed.is_empty() {
            spans.push(cursor);
            let hint = "Type part of a name";
            spans.push(Span::styled(hint, Style::new().fg(theme.faint)));
        } else {
            // The end is where the user types, so it is the start that has no room.
            let mut rows = pieces(&plain(typed), self.room() - 1);
            let shown = rows.pop().unwrap_or_default();
            spans.push(Span::styled(shown, Style::new().fg(theme.text)));
            spans.push(cursor);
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
        for (index, row) in laid.rows.into_iter().enumerate() {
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
    use halter_core::model::Effort;

    use super::*;
    use crate::model_choices::tests::made_up_choices;
    use crate::ui::theme::DARK;

    fn page() -> ModelPage {
        let choices = made_up_choices();
        ModelPage::new(choices.used[0].profile.clone(), choices)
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
            Asked::Use(profile) => Some((&profile.model.id, profile.model.effort)),
            Asked::Nothing | Asked::Close => None,
        }
    }

    fn shown(page: &ModelPage) -> String {
        let now = "2026-12-22T14:05:00Z".parse().unwrap();
        let (lines, _, _) = page.lines(now, &TimeZone::UTC, 100, &DARK);
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        lines.join("\n")
    }

    use KeyCode::{Backspace, Char, Down, Enter, Esc, Left, Right, Up};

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
            Named::One(profile) => Some(profile.model.id),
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
        let Named::One(profile) = page.named("deepseek-chat") else {
            panic!("one model has the whole name");
        };
        assert_eq!(profile.model.id, "deepseek-chat");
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
        assert!(shown(&page).contains("can empty the prompt cache"));
        press(&mut page, &[Down, Down, Left]);
        assert!(!shown(&page).contains("prompt cache"));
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
        assert_eq!(keys(&page), "return ← → /");
        press(&mut page, &[Down]);
        assert_eq!(keys(&page), "return /");
        press(&mut page, &[Down, Down]);
        assert_eq!(keys(&page), "return /");
        press(&mut page, &[Char('/')]);
        assert_eq!(keys(&page), "return ← →");
    }
}
