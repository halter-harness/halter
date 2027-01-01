//! The page /pages shows in place of the conversation: the pages of the project, their versions, and
//! what the user can do with each.

use std::ops::Range;
use std::path::{Path, PathBuf};

use halter_core::page_store::{KeptPage, PageList};
use halter_core::shown_page::{PageKind, PageOpening, ShownPage};
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::text_log::in_one_row;
use crate::ui::checkpoint_words::size;
use crate::ui::columns::{Column, Value, laid_out};
use crate::ui::cut_off_bar::time_ago;
use crate::ui::file_list::path_of;
use crate::ui::item_lines::{MARGIN, TEXT_START, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::notes_page::marked;
use crate::ui::theme::Theme;
use crate::ui::to_open::ToOpen;

/// How to get a page, where the project has none.
const HOW_TO_GET_ONE: &str = "Ask for a page, a report, a chart or a small app, and Halter shows it in your browser and lists it here.";

/// The pages of the project, or one step of what the user does with one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PagesPage {
    list: PageList,
    here: Here,
    /// Which page the keys act on.
    chosen: usize,
    step: Step,
}

/// What the page knows of the machine it runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Here {
    /// The folder that a relative path starts from.
    pub(crate) workspace: PathBuf,
    /// The user's home folder.
    pub(crate) home: Option<PathBuf>,
    /// Whether a browser can be opened here.
    pub(crate) has_browser: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// The list of pages.
    Pages,
    /// The versions of the chosen page, with the row the keys act on. The newest comes first.
    Versions(usize),
    /// The user types where the copy of `version` goes.
    Saving { version: u32, typed: String },
    /// The copy goes to another place than the one that was typed, or to a file that is there.
    Placing(Copy),
    /// The chosen page is about to be deleted.
    Deleting,
    /// The page's file changed while the user wrote.
    Choosing(Edited),
    /// What the user wrote is not in the page's file, for the reason in this title.
    Unwritten { title: String, edited: Edited },
    /// Something did not work, which takes more words than fit in one row.
    Telling { title: String, words: String },
    /// How to open the chosen page in a browser on another machine.
    Leading(WayIn),
}

/// A copy of a page for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Copy {
    /// The page.
    pub(crate) page: String,
    /// What the page is.
    pub(crate) kind: PageKind,
    /// Which version of it.
    pub(crate) version: u32,
    /// The file it goes to.
    pub(crate) place: PathBuf,
    /// Whether the user has said yes to this very place, and to what is there.
    pub(crate) agreed: bool,
    /// Whether a file is there, which it replaces.
    pub(crate) replaces: bool,
}

impl Copy {
    /// Whether it is the Markdown of a document, as the end of its name says, and not the page.
    pub(crate) fn is_markdown(&self) -> bool {
        self.kind == PageKind::Document && is_markdown(&self.place)
    }
}

/// What the user wrote for a page in their editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Edited {
    /// The page.
    pub(crate) page: String,
    /// The file it is made from.
    pub(crate) source: PathBuf,
    /// The text.
    pub(crate) text: String,
    /// The file that has it until the page's own file does, or why there is none.
    pub(crate) kept: Result<PathBuf, String>,
}

/// How a browser gets to a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WayIn {
    /// The address.
    pub(crate) address: String,
    /// The command that brings the port to the user's own machine, when Halter runs on another one.
    pub(crate) forward: Option<String>,
}

/// What a key asks of the project's pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PagesAsk {
    /// Show them, with `show_pages`.
    Show,
    /// Give a way in to this page, for a browser elsewhere.
    LeadTo(ShownPage),
    /// Save this copy.
    Save(Copy),
    /// Open the file of this page, which is at this path, in the user's editor.
    Edit(String, PathBuf),
    /// Write this, whatever the file has now.
    Replace(Edited),
    /// Delete this page.
    Delete(String),
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// To close the page.
    Close,
    /// To open this in the browser.
    Open(ToOpen),
    /// To do this with the pages.
    Do(PagesAsk),
    /// To say this.
    Say(&'static str),
}

const ALL_GONE: &str = "Newer pages took the room of this one, so no version of it is left.";

impl PagesPage {
    /// The list, on the page that was shown last.
    pub(crate) fn new(list: PageList, here: Here) -> PagesPage {
        PagesPage {
            list,
            here,
            chosen: 0,
            step: Step::Pages,
        }
    }

    /// Takes in the pages as they are after something was done with one, and stays on the same one.
    pub(crate) fn changed(&mut self, list: PageList) {
        let name = self.page().map(|page| page.name.clone());
        let same = list
            .pages
            .iter()
            .position(|page| Some(&page.name) == name.as_ref());
        self.chosen = same.unwrap_or(self.chosen.min(list.pages.len().saturating_sub(1)));
        self.list = list;
        self.step = Step::Pages;
    }

    /// Asks whether `copy` may go to its place.
    pub(crate) fn ask_about(&mut self, copy: Copy) {
        self.step = Step::Placing(copy);
    }

    /// Asks which text the page's file is to have.
    pub(crate) fn ask_which(&mut self, edited: Edited) {
        self.step = Step::Choosing(edited);
    }

    /// Says with `title` why what the user wrote is not in the page's file, and where it is.
    pub(crate) fn say_unwritten(&mut self, title: String, edited: Edited) {
        self.step = Step::Unwritten { title, edited };
    }

    /// Says `words` under `title` until the user goes back. Returns whether it does, which it does not
    /// while the user types or is asked something.
    pub(crate) fn tell(&mut self, title: &str, words: &str) -> bool {
        let is_free = matches!(
            self.step,
            Step::Pages | Step::Versions(_) | Step::Telling { .. }
        );
        if is_free {
            self.step = Step::Telling {
                title: title.to_owned(),
                words: words.to_owned(),
            };
        }
        is_free
    }

    /// Shows the way in to the chosen page.
    pub(crate) fn lead(&mut self, way_in: WayIn) {
        self.step = Step::Leading(way_in);
    }

    /// Puts pasted text at the end of a path that is typed.
    pub(crate) fn take_paste(&mut self, text: &str) {
        if let Step::Saving { typed, .. } = &mut self.step {
            typed.extend(text.trim().chars().filter(|letter| !letter.is_control()));
        }
    }

    fn page(&self) -> Option<&KeptPage> {
        self.list.pages.get(self.chosen)
    }

    /// The newest version of the chosen page, as what opens it takes it.
    fn newest(&self) -> Option<ShownPage> {
        let page = self.page()?;
        Some(ShownPage {
            page: page.name.clone(),
            version: page.versions.last()?.number,
            title: page.title.clone(),
            kind: page.kind,
            opening: PageOpening::OnKey,
        })
    }

    fn is_app(&self) -> bool {
        self.page().is_some_and(|page| page.kind == PageKind::App)
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        match std::mem::replace(&mut self.step, Step::Pages) {
            Step::Pages => self.key_in_the_list(code),
            Step::Versions(row) => self.key_in_versions(code, row),
            Step::Saving { version, typed } => self.key_in_a_path(code, version, typed),
            Step::Placing(copy) => match code {
                KeyCode::Char('y' | 'Y') => Asked::Do(PagesAsk::Save(Copy {
                    agreed: true,
                    ..copy
                })),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                    self.step = Step::Saving {
                        version: copy.version,
                        typed: copy.place.to_string_lossy().into_owned(),
                    };
                    Asked::Nothing
                }
                _ => self.stay(Step::Placing(copy)),
            },
            Step::Deleting => match (code, self.page()) {
                (KeyCode::Char('y' | 'Y'), Some(page)) => {
                    Asked::Do(PagesAsk::Delete(page.name.clone()))
                }
                (KeyCode::Char('n' | 'N') | KeyCode::Esc, _) | (_, None) => Asked::Nothing,
                (_, Some(_)) => self.stay(Step::Deleting),
            },
            Step::Choosing(edited) => match code {
                KeyCode::Char('y' | 'Y') => Asked::Do(PagesAsk::Replace(edited)),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => self.stay(Step::Unwritten {
                    title: "The file stays as it is".to_owned(),
                    edited,
                }),
                _ => self.stay(Step::Choosing(edited)),
            },
            Step::Unwritten { title, edited } => match code {
                KeyCode::Enter => Asked::Do(PagesAsk::Replace(edited)),
                KeyCode::Esc | KeyCode::Char('q') => Asked::Nothing,
                _ => self.stay(Step::Unwritten { title, edited }),
            },
            Step::Telling { title, words } => match code {
                KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') => Asked::Nothing,
                _ => self.stay(Step::Telling { title, words }),
            },
            Step::Leading(way_in) => match (code, self.newest()) {
                (KeyCode::Enter, Some(newest)) => {
                    self.step = Step::Leading(way_in);
                    Asked::Do(PagesAsk::LeadTo(newest))
                }
                (KeyCode::Esc | KeyCode::Char('q'), _) => Asked::Nothing,
                _ => self.stay(Step::Leading(way_in)),
            },
        }
    }

    fn stay(&mut self, step: Step) -> Asked {
        self.step = step;
        Asked::Nothing
    }

    fn key_in_the_list(&mut self, code: KeyCode) -> Asked {
        let last = self.list.pages.len().saturating_sub(1);
        match code {
            KeyCode::Esc | KeyCode::Char('q') => return Asked::Close,
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => self.chosen = (self.chosen + 1).min(last),
            _ => {}
        }
        let Some(page) = self.page() else {
            return Asked::Nothing;
        };
        match (code, self.newest()) {
            (KeyCode::Char('d' | 'D'), _) => self.stay(Step::Deleting),
            (KeyCode::Char('e' | 'E'), _) => Asked::Do(PagesAsk::Edit(
                page.name.clone(),
                PathBuf::from(&page.source),
            )),
            (KeyCode::Enter | KeyCode::Char('s' | 'S' | 'v' | 'V'), None) => Asked::Say(ALL_GONE),
            (KeyCode::Enter, Some(newest)) if !self.here.has_browser => {
                Asked::Do(PagesAsk::LeadTo(newest))
            }
            (KeyCode::Enter, Some(newest)) => Asked::Open(ToOpen::Page(newest)),
            (KeyCode::Char('s' | 'S'), Some(ShownPage { version, .. })) => {
                let typed = self.first_place(page, None);
                self.stay(Step::Saving { version, typed })
            }
            (KeyCode::Char('v' | 'V'), Some(_)) => self.stay(Step::Versions(0)),
            _ => Asked::Nothing,
        }
    }

    fn key_in_versions(&mut self, code: KeyCode, row: usize) -> Asked {
        let Some(page) = self.page() else {
            return Asked::Nothing;
        };
        let last = page.versions.len().saturating_sub(1);
        let number = page.versions.iter().rev().nth(row).map(|one| one.number);
        let step = match code {
            KeyCode::Esc | KeyCode::Char('q') => return Asked::Nothing,
            KeyCode::Up => Step::Versions(row.saturating_sub(1)),
            KeyCode::Down => Step::Versions((row + 1).min(last)),
            KeyCode::Enter if !self.here.has_browser => {
                self.step = Step::Versions(row);
                return Asked::Say("Halter can't open a browser here. Save a copy with s.");
            }
            KeyCode::Enter => {
                let name = page.name.clone();
                self.step = Step::Versions(row);
                return number.map_or(Asked::Nothing, |version| {
                    Asked::Open(ToOpen::OnePageVersion(name, version))
                });
            }
            KeyCode::Char('s' | 'S') if let Some(version) = number => Step::Saving {
                version,
                typed: self.first_place(page, (row > 0).then_some(version)),
            },
            _ => Step::Versions(row),
        };
        self.stay(step)
    }

    fn key_in_a_path(&mut self, code: KeyCode, version: u32, mut typed: String) -> Asked {
        match code {
            KeyCode::Esc => return Asked::Nothing,
            KeyCode::Backspace => {
                typed.pop();
            }
            KeyCode::Tab if !self.is_app() => typed = with_the_other_ending(&typed),
            KeyCode::Char(letter) => typed.push(letter),
            KeyCode::Enter => {
                let copy = self.page().map(|page| Copy {
                    page: page.name.clone(),
                    kind: page.kind,
                    version,
                    place: self.place(&typed),
                    agreed: false,
                    replaces: false,
                });
                self.step = Step::Saving { version, typed };
                return copy.map_or(Asked::Nothing, |copy| Asked::Do(PagesAsk::Save(copy)));
            }
            _ => {}
        }
        self.stay(Step::Saving { version, typed })
    }

    fn place(&self, typed: &str) -> PathBuf {
        path_of(typed, &self.here.workspace, self.here.home.as_deref())
    }

    /// Where a copy of `page` goes when the user types nothing else. An `earlier` version has its number
    /// in the name.
    fn first_place(&self, page: &KeptPage, earlier: Option<u32>) -> String {
        let stem = Path::new(&page.source).file_stem().unwrap_or_default();
        let stem = in_one_row(&stem.to_string_lossy());
        let number = earlier.map_or_else(String::new, |version| format!("-version-{version}"));
        let has_desktop = |home: &PathBuf| home.join("Desktop").is_dir();
        let folder = match &self.here.home {
            Some(home) if has_desktop(home) => "~/Desktop/",
            Some(_) => "~/",
            None => "",
        };
        format!("{folder}{stem}{number}.html")
    }

    /// Whether esc goes back to the list, and not to the conversation.
    pub(crate) fn is_in_a_step(&self) -> bool {
        self.step != Step::Pages
    }

    /// The page's keys in few words, for a small window.
    pub(crate) fn short_keys(&self, keys: &KeyNames) -> Vec<KeyHint> {
        let hint = KeyHint::new;
        let open = if self.here.has_browser {
            "open"
        } else {
            "get an address"
        };
        match &self.step {
            Step::Pages if !self.list.pages.is_empty() => vec![
                hint(keys.send, open),
                hint("s", "save"),
                hint("e", "edit"),
                hint("v", "versions"),
                hint("d", "delete"),
            ],
            Step::Versions(_) => vec![hint(keys.send, "open"), hint("s", "save")],
            Step::Pages
            | Step::Saving { .. }
            | Step::Placing(_)
            | Step::Deleting
            | Step::Choosing(_)
            | Step::Unwritten { .. }
            | Step::Telling { .. }
            | Step::Leading(_) => self.keys(keys),
        }
    }

    /// The page's keys, for its foot.
    pub(crate) fn keys(&self, keys: &KeyNames) -> Vec<KeyHint> {
        let hint = KeyHint::new;
        match &self.step {
            Step::Pages if self.list.pages.is_empty() => Vec::new(),
            Step::Pages => vec![
                hint("↑ ↓", "choose a page"),
                hint(
                    keys.send,
                    if self.here.has_browser {
                        "open it in your browser"
                    } else {
                        "get an address for your browser"
                    },
                ),
                hint("s", "save a copy where you want it"),
                hint("e", "edit its file in your editor"),
                hint("v", "see its versions"),
                hint("d", "delete it"),
            ],
            Step::Versions(_) => vec![
                hint("↑ ↓", "choose a version"),
                hint(keys.send, "open it in your browser"),
                hint("s", "save a copy where you want it"),
            ],
            Step::Saving { .. } if self.is_app() => vec![hint(keys.send, "save it")],
            Step::Saving { typed, .. } => vec![
                hint(keys.send, "save it"),
                hint(
                    "tab",
                    if is_markdown(Path::new(typed)) {
                        "save the page instead"
                    } else {
                        "save the Markdown instead"
                    },
                ),
            ],
            Step::Placing(copy) if copy.replaces => {
                vec![hint("y", "replace the file"), hint("n", "change the path")]
            }
            Step::Placing(_) => vec![hint("y", "save it there"), hint("n", "change the path")],
            Step::Deleting => vec![hint("y", "delete it"), hint("n", "keep it")],
            Step::Choosing(_) => vec![
                hint("y", "write yours over it"),
                hint("n", "leave the file as it is"),
            ],
            Step::Unwritten { .. } => vec![hint(keys.send, "write yours to the file")],
            Step::Telling { .. } => Vec::new(),
            Step::Leading(_) => vec![hint(keys.send, "make a new address")],
        }
    }

    /// The page's lines at `now` for a window `width` columns wide, which of them the keys act on and
    /// how many stand above the first of those.
    pub(crate) fn lines(
        &self,
        now: Timestamp,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Range<usize>, usize) {
        let mut page = Drawing::new(width, theme);
        let title = self.page().map(|page| in_one_row(&page.title));
        let title = title.unwrap_or_default();
        match &self.step {
            Step::Pages => self.list_lines(&mut page, now),
            Step::Versions(row) => self.version_lines(&mut page, *row, now),
            Step::Saving { version, typed } => {
                page.title(&format!("Save a copy of {title}"));
                page.keep_in_sight(&format!("{typed}▏"));
                let place = self.place(typed);
                page.space();
                page.quiet(&if is_markdown(&place) && !self.is_app() {
                    format!(
                        "The Markdown of version {version} goes to {}. Its pictures and data stay \
                         behind.",
                        place.display()
                    )
                } else {
                    format!(
                        "Version {version} goes to {} as one HTML file, which works without Halter.",
                        place.display()
                    )
                });
                if self.is_app() {
                    page.quiet(
                        "The copy can send what is on it to another computer, as any app can. \
                         Whoever opens it should know that.",
                    );
                }
                if !self.here.has_browser {
                    page.quiet("That is on the machine that Halter runs on.");
                }
            }
            Step::Placing(copy) => {
                page.title(&format!("Save a copy of {title}"));
                page.say(&in_one_row(&copy.place.to_string_lossy()), theme.text);
                page.space();
                page.quiet(if copy.replaces {
                    "A file is there already. The copy takes its place, and what it holds is gone."
                } else {
                    "A link leads there from the path you typed."
                });
            }
            Step::Deleting => {
                let page_here = self.page();
                let count = page_here.map_or(0, |page| page.versions.len());
                page.title(&format!("Delete {title}?"));
                page.quiet(&match count {
                    1 => "Its one version goes for good.".to_owned(),
                    count => format!("Its {count} versions go for good."),
                });
                let source = page_here.map_or_else(String::new, |page| in_one_row(&page.source));
                page.quiet(&format!("The file it was made from stays: {source}"));
            }
            Step::Choosing(edited) => {
                page.title("The file changed while you were editing");
                page.say(&in_one_row(&edited.source.to_string_lossy()), theme.text);
                page.space();
                page.where_it_is(edited);
                page.space();
                page.keep_in_sight("Do you want to write yours over what is there?");
            }
            Step::Unwritten { title, edited } => {
                page.title(title);
                page.where_it_is(edited);
            }
            Step::Telling { title, words } => {
                page.title(title);
                page.quiet(words);
            }
            Step::Leading(way_in) => {
                page.title(&format!("Open {title} on your own machine"));
                if let Some(forward) = &way_in.forward {
                    page.quiet("Run this there first, and leave it running:");
                    page.say(forward, theme.text);
                    page.space();
                    page.quiet(
                        "It ends in the address that this machine knows of itself. If you gave ssh \
                         another one, put that there.",
                    );
                    page.space();
                }
                page.quiet("Then open this address in your browser:");
                page.keep_in_sight(&way_in.address);
                page.space();
                page.quiet("It works once, within a minute.");
            }
        }
        page.done()
    }

    fn list_lines(&self, page: &mut Drawing<'_>, now: Timestamp) {
        page.title("Pages");
        if self.list.pages.is_empty() {
            page.quiet(HOW_TO_GET_ONE);
        } else {
            let (text, quiet) = (page.theme.text, page.theme.quiet);
            let rows: Vec<Vec<Value>> = self
                .list
                .pages
                .iter()
                .map(|kept| {
                    let newest = kept.versions.last();
                    let number = newest.map(|newest| newest.number.to_string());
                    let bytes = newest.map(|newest| size(newest.bytes));
                    let kind = match kept.kind {
                        PageKind::Document => "Document",
                        PageKind::App => "App",
                    };
                    vec![
                        (in_one_row(&kept.title), text),
                        (kind.to_owned(), quiet),
                        (number.unwrap_or_else(|| "none left".to_owned()), quiet),
                        (time_ago(kept.shown_at, now), quiet),
                        (bytes.unwrap_or_default(), quiet),
                    ]
                })
                .collect();
            page.table(&PAGE_COLUMNS, &rows, self.chosen);
        }
        for problem in &self.list.damaged {
            page.space();
            page.quiet(&format!(
                "A version can't be shown. {}",
                in_one_row(problem)
            ));
        }
    }

    fn version_lines(&self, page: &mut Drawing<'_>, row: usize, now: Timestamp) {
        let Some(kept) = self.page() else {
            return;
        };
        page.title(&format!("Versions of {}", in_one_row(&kept.title)));
        let (text, quiet) = (page.theme.text, page.theme.quiet);
        let versions = kept.versions.iter().rev();
        let rows: Vec<Vec<Value>> = versions
            .map(|version| {
                vec![
                    (version.number.to_string(), text),
                    (time_ago(version.shown_at, now), quiet),
                    (size(version.bytes), quiet),
                ]
            })
            .collect();
        page.table(&VERSION_COLUMNS, &rows, row);
        page.space();
        page.space();
        page.quiet(&format!(
            "The page is made from {}",
            in_one_row(&kept.source)
        ));
        match kept.removed {
            0 => {}
            1 => page.quiet("1 older version was removed to make room."),
            removed => page.quiet(&format!(
                "{removed} older versions were removed to make room."
            )),
        }
    }
}

const PAGE_COLUMNS: [Column; 5] = [
    column("Page", 0),
    column("Kind", 3),
    column("Version", 2),
    column("Changed", 1),
    column("Size", 4),
];

const VERSION_COLUMNS: [Column; 3] = [column("Version", 0), column("Shown", 0), column("Size", 1)];

const fn column(heading: &'static str, goes: u8) -> Column {
    Column {
        heading,
        above: "",
        goes,
    }
}

/// The lines of the page as they are put together.
struct Drawing<'a> {
    lines: Vec<Line<'static>>,
    width: usize,
    theme: &'a Theme,
    /// The lines the keys act on, and how many stand above the first that they can.
    chosen: (Range<usize>, usize),
}

impl<'a> Drawing<'a> {
    fn new(width: usize, theme: &'a Theme) -> Drawing<'a> {
        Drawing {
            lines: Vec::new(),
            width,
            theme,
            chosen: (0..0, 0),
        }
    }

    fn title(&mut self, title: &str) {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        self.rows(title, bold);
        self.space();
    }

    fn space(&mut self) {
        self.lines.push(Line::default());
    }

    fn quiet(&mut self, words: &str) {
        self.say(words, self.theme.quiet);
    }

    fn say(&mut self, words: &str, colour: ratatui::style::Color) {
        self.rows(words, Style::new().fg(colour));
    }

    /// Says which file has what the user wrote.
    fn where_it_is(&mut self, edited: &Edited) {
        match &edited.kept {
            Ok(place) => {
                self.quiet("What you wrote is kept in this file:");
                self.keep_in_sight(&in_one_row(&place.to_string_lossy()));
            }
            Err(why) => self.keep_in_sight(&format!(
                "What you wrote is nowhere else, and it is gone once you leave this page. Halter \
                 can't keep it: {}.",
                in_one_row(why)
            )),
        }
    }

    /// Shows `words`, which a window with too little room for the page shows before anything else.
    fn keep_in_sight(&mut self, words: &str) {
        let first = self.lines.len();
        self.say(words, self.theme.text);
        self.chosen = (first..self.lines.len(), first);
    }

    fn rows(&mut self, words: &str, style: Style) {
        for row in wrap(words, self.room()) {
            let edge = Span::raw(" ".repeat(TEXT_START));
            self.lines
                .push(Line::from(vec![edge, Span::styled(row, style)]));
        }
    }

    fn room(&self) -> usize {
        self.width.saturating_sub(TEXT_START + MARGIN).max(1)
    }

    fn table(&mut self, columns: &[Column], rows: &[Vec<Value>], chosen: usize) {
        let laid = laid_out(columns, rows, self.room(), self.theme);
        for headings in laid.headings {
            let edge = Span::raw(" ".repeat(TEXT_START));
            let headings = std::iter::once(edge).chain(headings);
            self.lines.push(Line::from_iter(headings));
        }
        let first = self.lines.len();
        self.chosen = (first + chosen..first + chosen + 1, first);
        for (index, row) in laid.rows.into_iter().enumerate() {
            let row = marked(vec![row], index == chosen, self.width, self.theme);
            self.lines.extend(row);
        }
    }

    fn done(self) -> (Vec<Line<'static>>, Range<usize>, usize) {
        (self.lines, self.chosen.0, self.chosen.1)
    }
}

fn is_markdown(place: &Path) -> bool {
    let ending = place.extension();
    ending.is_some_and(|ending| {
        ending.eq_ignore_ascii_case("md") || ending.eq_ignore_ascii_case("markdown")
    })
}

/// The path that is `typed` with the ending of the other kind of copy.
fn with_the_other_ending(typed: &str) -> String {
    let other = if is_markdown(Path::new(typed)) {
        "html"
    } else {
        "md"
    };
    let stem = [".html", ".md", ".markdown"]
        .iter()
        .find_map(|ending| typed.strip_suffix(ending));
    format!("{}.{other}", stem.unwrap_or(typed))
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::page_store::KeptVersion;

    use super::*;
    use crate::ui::key_names::MAC;
    use crate::ui::theme::DARK;

    /// Four made-up pages. The newest one has two versions, the third one is an app, and the last one has
    /// none left.
    pub(crate) fn made_up_pages() -> PageList {
        let page = |name: &str, title: &str, shown_at: &str, versions: &[(u32, &str, u64)]| {
            let versions = versions
                .iter()
                .map(|(number, shown_at, bytes)| KeptVersion {
                    number: *number,
                    shown_at: shown_at.parse().expect("a valid time"),
                    bytes: *bytes,
                });
            KeptPage {
                name: format!("{name}-1a2b3c4d5e6f"),
                source: format!("/home/maya/shop/{name}.md"),
                title: title.to_owned(),
                kind: PageKind::Document,
                shown_at: shown_at.parse().expect("a valid time"),
                versions: versions.collect(),
                removed: 0,
            }
        };
        let (first, second) = ("2026-12-22T13:00:00Z", "2026-12-22T14:01:00Z");
        let mut agents = page(
            "agents",
            "Three agents on one task set",
            second,
            &[(4, first, 6300), (5, second, 6500)],
        );
        agents.removed = 3;
        let mut cost = page("cost", "Cost of each model", "2026-12-19T14:00:00Z", &[]);
        cost.removed = 2;
        let (shown_at, versions) = (
            "2026-12-21T09:00:00Z",
            [(1, "2026-12-21T09:00:00Z", 19_400)],
        );
        let mut budget = page("budget", "Retry budget calculator", shown_at, &versions);
        budget.kind = PageKind::App;
        budget.source = "/home/maya/shop/budget.html".to_owned();
        PageList {
            pages: vec![
                agents,
                page("design", "The shop's design", first, &[(1, first, 31_800)]),
                budget,
                cost,
            ],
            damaged: Vec::new(),
        }
    }

    pub(crate) fn here(has_browser: bool) -> Here {
        Here {
            workspace: PathBuf::from("/home/maya/shop"),
            home: Some(PathBuf::from("/home/maya")),
            has_browser,
        }
    }

    const AGENTS: &str = "agents-1a2b3c4d5e6f";

    fn page() -> PagesPage {
        PagesPage::new(made_up_pages(), here(true))
    }

    fn press(page: &mut PagesPage, keys: &str) -> Asked {
        let mut asked = Asked::Nothing;
        for key in keys.chars() {
            asked = page.take_key(match key {
                '\n' => KeyCode::Enter,
                '\t' => KeyCode::Tab,
                '<' => KeyCode::Backspace,
                'v' if page.step == Step::Pages => KeyCode::Char('v'),
                '↓' => KeyCode::Down,
                '↑' => KeyCode::Up,
                '⎋' => KeyCode::Esc,
                key => KeyCode::Char(key),
            });
        }
        asked
    }

    #[test]
    fn return_opens_the_newest_version_and_in_the_versions_the_one_it_is_on() {
        let mut page = page();
        let Asked::Open(ToOpen::Page(shown)) = press(&mut page, "\n") else {
            panic!("it opens");
        };
        assert_eq!((shown.page.as_str(), shown.version), (AGENTS, 5));
        let older = ToOpen::OnePageVersion(AGENTS.to_owned(), 4);
        assert_eq!(press(&mut page, "v↓↓\n"), Asked::Open(older));
        let newest = ToOpen::OnePageVersion(AGENTS.to_owned(), 5);
        assert_eq!(press(&mut page, "↑\n"), Asked::Open(newest));
        // The versions stay, and esc goes back to the list first.
        assert!(page.is_in_a_step());
        assert_eq!(press(&mut page, "⎋"), Asked::Nothing);
        assert_eq!(press(&mut page, "⎋"), Asked::Close);
    }

    #[test]
    fn the_arrows_walk_the_list_and_stop_at_its_ends() {
        let mut page = page();
        for (keys, name) in [
            ("↑", "agents-1a2b3c4d5e6f"),
            ("↓↓↑", "design-1a2b3c4d5e6f"),
            ("↓↓↓↓↑", "budget-1a2b3c4d5e6f"),
            ("↑↑↑", "agents-1a2b3c4d5e6f"),
        ] {
            press(&mut page, keys);
            let deleted = PagesAsk::Delete(name.to_owned());
            assert_eq!(press(&mut page, "dy"), Asked::Do(deleted), "{keys}");
        }
    }

    #[test]
    fn the_row_that_the_keys_act_on_is_the_one_to_keep_in_sight() {
        let mut page = page();
        for (keys, words, above) in [
            ("", "Three agents on one task set", 0),
            ("↓", "The shop's design", 1),
            ("↓", "Retry budget calculator", 2),
            ("↓", "Cost of each model", 3),
            ("↑↑↑v↓", "4 ", 1),
        ] {
            press(&mut page, keys);
            let (lines, chosen, first) = page.lines(Timestamp::UNIX_EPOCH, 80, &DARK);
            assert_eq!(chosen, first + above..first + above + 1);
            let row = lines[chosen.start].to_string();
            assert!(row.contains(words), "{row}");
        }
    }

    #[test]
    fn a_page_with_no_version_left_can_only_be_edited_or_deleted() {
        let mut page = page();
        press(&mut page, "↓↓↓");
        for key in ["\n", "s", "v"] {
            assert_eq!(press(&mut page, key), Asked::Say(ALL_GONE), "{key}");
            assert!(!page.is_in_a_step());
        }
        let name = "cost-1a2b3c4d5e6f".to_owned();
        let source = PathBuf::from("/home/maya/shop/cost.md");
        let edit = PagesAsk::Edit(name.clone(), source);
        assert_eq!(press(&mut page, "e"), Asked::Do(edit));
        assert_eq!(press(&mut page, "dy"), Asked::Do(PagesAsk::Delete(name)));
    }

    #[test]
    fn a_title_can_not_turn_around_what_the_user_is_asked() {
        let mut list = made_up_pages();
        list.pages[0].title = "Notes\u{202e}\nDelete nothing".to_owned();
        let mut page = PagesPage::new(list, here(true));
        press(&mut page, "d");
        let (lines, ..) = page.lines(Timestamp::UNIX_EPOCH, 80, &DARK);
        let shown = lines[0].to_string();
        assert!(
            shown.contains("Delete Notes\\u{202e}\\nDelete nothing?"),
            "{shown}"
        );
    }

    #[test]
    fn a_page_is_deleted_only_after_a_yes() {
        let mut page = page();
        for keys in ["dn", "d⎋", "dx⎋"] {
            assert_eq!(press(&mut page, keys), Asked::Nothing, "{keys}");
            assert!(!page.is_in_a_step(), "{keys}");
        }
        let delete = PagesAsk::Delete(AGENTS.to_owned());
        assert_eq!(press(&mut page, "dy"), Asked::Do(delete));
    }

    fn saved(asked: Asked) -> (String, u32) {
        let Asked::Do(PagesAsk::Save(copy)) = asked else {
            panic!("it is saved: {asked:?}");
        };
        assert!(!copy.agreed && !copy.replaces);
        (copy.place.to_string_lossy().into_owned(), copy.version)
    }

    #[test]
    fn a_copy_goes_where_the_user_says() {
        let mut page = page();
        // This home has no Desktop.
        let place = "/home/maya/agents.html".to_owned();
        assert_eq!(saved(press(&mut page, "s\n")), (place, 5));
        // What was typed is still there to be changed.
        let place = "/home/maya/agents.md".to_owned();
        assert_eq!(saved(press(&mut page, "\t\n")), (place, 5));
        let place = "/home/maya/agents.html".to_owned();
        assert_eq!(saved(press(&mut page, "\t\n")), (place, 5));
        let place = "/home/maya/agents.html2".to_owned();
        assert_eq!(saved(press(&mut page, "2\n")), (place, 5));
        let all_of_it = "<".repeat("~/agents.html2".len());
        press(&mut page, &all_of_it);
        page.take_paste(" out/q.html\n");
        let place = "/home/maya/shop/out/q.html".to_owned();
        assert_eq!(saved(press(&mut page, "\n")), (place, 5));

        let place = "/home/maya/agents-version-4.html".to_owned();
        assert_eq!(saved(press(&mut page, "⎋v↓s\n")), (place, 4));
        // The newest one keeps the plain name among the versions too.
        let place = "/home/maya/agents.html".to_owned();
        assert_eq!(saved(press(&mut page, "⎋vs\n")), (place, 5));
    }

    #[test]
    fn a_copy_goes_to_the_desktop_of_a_home_that_has_one() {
        let name = format!("halter-pages-desktop-{}", std::process::id());
        let home = std::env::temp_dir().join(name);
        std::fs::create_dir_all(home.join("Desktop")).unwrap();
        let here = Here {
            home: Some(home.clone()),
            ..here(true)
        };
        let mut page = PagesPage::new(made_up_pages(), here);
        let asked = press(&mut page, "s\n");
        std::fs::remove_dir_all(&home).unwrap();
        let place = home.join("Desktop/agents.html");
        assert_eq!(saved(asked), (place.to_string_lossy().into_owned(), 5));
    }

    #[test]
    fn an_app_is_saved_only_as_itself() {
        let mut page = page();
        press(&mut page, "↓↓");
        let Asked::Open(ToOpen::Page(shown)) = press(&mut page, "\n") else {
            panic!("it opens");
        };
        assert_eq!((shown.kind, shown.version), (PageKind::App, 1));
        // The key for the Markdown does nothing, and a name that ends like one changes nothing.
        let place = "/home/maya/budget.html".to_owned();
        assert_eq!(saved(press(&mut page, "s\t\n")), (place, 1));
        press(&mut page, "<<<<");
        let Asked::Do(PagesAsk::Save(copy)) = press(&mut page, "md\n") else {
            panic!("it is saved");
        };
        assert!(copy.place.ends_with("budget.md") && !copy.is_markdown());
        // The sentence says so too, unlike for a document.
        let sentence = |page: &PagesPage| {
            let (lines, ..) = page.lines(Timestamp::UNIX_EPOCH, 200, &DARK);
            let lines: Vec<String> = lines.iter().map(Line::to_string).collect();
            lines.join("\n")
        };
        let of_the_app = sentence(&page);
        assert!(of_the_app.contains("as one HTML file"), "{of_the_app}");
        press(&mut page, "⎋↑↑s\t");
        let of_the_document = sentence(&page);
        let start = "The Markdown of version 5 goes to /home/maya/agents.md.";
        assert!(of_the_document.contains(start), "{of_the_document}");
    }

    #[test]
    fn a_place_that_needs_a_yes_gets_it_or_can_be_changed() {
        let mut page = page();
        let copy = Copy {
            kind: PageKind::Document,
            page: AGENTS.to_owned(),
            version: 5,
            place: PathBuf::from("/home/maya/agents.html"),
            agreed: false,
            replaces: true,
        };
        for (replaces, does) in [(false, "save it there"), (true, "replace the file")] {
            page.ask_about(Copy {
                replaces,
                ..copy.clone()
            });
            assert_eq!(page.keys(&MAC)[0], KeyHint::new("y", does));
        }
        page.ask_about(copy.clone());
        assert_eq!(press(&mut page, "\n"), Asked::Nothing);
        let agreed = Copy {
            agreed: true,
            ..copy.clone()
        };
        assert_eq!(press(&mut page, "y"), Asked::Do(PagesAsk::Save(agreed)));

        page.ask_about(copy);
        press(&mut page, "n");
        let place = "/home/maya/agents.md".to_owned();
        assert_eq!(saved(press(&mut page, "\t\n")), (place, 5));
    }

    #[test]
    fn what_the_user_wrote_goes_over_the_changed_file_or_beside_it() {
        let mut page = page();
        let edited = Edited {
            page: AGENTS.to_owned(),
            source: PathBuf::from("/home/maya/shop/agents.md"),
            text: "mine".to_owned(),
            kept: Ok(PathBuf::from(
                "/home/maya/.halter/pages/shop/unsaved/a-1.md",
            )),
        };
        page.ask_which(edited.clone());
        assert_eq!(press(&mut page, "\n"), Asked::Nothing);
        let replace = PagesAsk::Replace(edited.clone());
        assert_eq!(press(&mut page, "y"), Asked::Do(replace));
        for key in ["n", "⎋"] {
            page.ask_which(edited.clone());
            assert_eq!(press(&mut page, key), Asked::Nothing, "{key}");
            // The page with the place of the text stays until the user leaves it.
            assert_eq!(press(&mut page, "x"), Asked::Nothing, "{key}");
            assert!(page.is_in_a_step(), "{key}");
            press(&mut page, "⎋");
            assert!(!page.is_in_a_step(), "{key}");
        }
        page.say_unwritten("The file can't be written".to_owned(), edited.clone());
        let replace = PagesAsk::Replace(edited);
        assert_eq!(press(&mut page, "\n"), Asked::Do(replace));
    }

    #[test]
    fn a_failure_is_told_in_full_and_takes_nothing_that_the_user_types() {
        let mut page = page();
        for keys in ["", "v"] {
            press(&mut page, keys);
            assert!(page.tell("The page didn't open", "No browser came."));
            assert_eq!(press(&mut page, "x"), Asked::Nothing);
            assert!(page.is_in_a_step());
            assert_eq!(press(&mut page, "⎋"), Asked::Nothing);
            assert!(!page.is_in_a_step());
        }
        press(&mut page, "s");
        assert!(!page.tell("The page didn't open", "No browser came."));
        let place = "/home/maya/agents.html".to_owned();
        assert_eq!(saved(press(&mut page, "\n")), (place, 5));
    }

    #[test]
    fn without_a_browser_return_asks_for_an_address_each_time() {
        let mut page = PagesPage::new(made_up_pages(), here(false));
        let ask = Asked::Do(PagesAsk::LeadTo(page.newest().unwrap()));
        assert_eq!(press(&mut page, "\n"), ask);
        page.lead(WayIn {
            address: "http://127.0.0.1:4100/open/made-up".to_owned(),
            forward: None,
        });
        assert_eq!(press(&mut page, "\n"), ask);
        assert!(page.is_in_a_step());
        assert_eq!(press(&mut page, "⎋"), Asked::Nothing);
        assert!(!page.is_in_a_step());
        assert!(matches!(press(&mut page, "v\n"), Asked::Say(_)));
    }

    #[test]
    fn the_user_stays_on_their_page_when_another_one_is_newer() {
        let mut page = page();
        press(&mut page, "↓");
        let mut list = made_up_pages();
        list.pages.swap(0, 1);
        page.changed(list.clone());
        assert_eq!(page.page().unwrap().title, "The shop's design");
        // It was deleted, so the one that takes its row is next.
        list.pages.remove(0);
        page.changed(list);
        assert_eq!(page.page().unwrap().title, "Three agents on one task set");
        page.changed(PageList::default());
        assert_eq!(press(&mut page, "\n"), Asked::Nothing);
    }
}
