//! What the user chose for the screen, kept in `ui.toml` in Halter's home folder so the next session
//! opens the same way.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use toml::{Table, Value};

use crate::ui::layout::{Spacing, View};
use crate::ui::theme::ThemeName;

/// One setting the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    /// The view from /view.
    View(View),
    /// The spacing from /spacing.
    Spacing(Spacing),
    /// The theme from /theme.
    Theme(ThemeName),
    /// The bell from /bell.
    Bell(Bell),
    /// Who writes the titles, from the settings page.
    StepTitles(StepTitles),
    /// What a new page does, from /open-pages.
    OpenPages(OpenPages),
}

/// Whether a page opens in the browser by itself when a session shows it for the first time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum OpenPages {
    /// It opens.
    #[default]
    On,
    /// It waits for the user's key.
    Off,
}

/// Whether the terminal's bell rings when Halter waits for the user or a long prompt ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Bell {
    /// It rings.
    #[default]
    On,
    /// It never rings.
    Off,
}

/// Who writes the titles of the parts of the work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum StepTitles {
    /// The session's model, in small calls beside the work.
    #[default]
    Descriptive,
    /// Halter, by the files and commands of the steps.
    FileNames,
}

/// The settings kept from earlier sessions. One that is missing is left to the screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    /// The view to open in.
    pub(crate) view: Option<View>,
    /// The spacing to use whatever the window's size.
    pub(crate) spacing: Option<Spacing>,
    /// The theme to draw in.
    pub(crate) theme: Option<ThemeName>,
    /// Whether the bell rings.
    pub(crate) bell: Option<Bell>,
    /// Who writes the titles.
    pub(crate) step_titles: Option<StepTitles>,
    /// Whether a page opens in the browser by itself.
    pub(crate) open_pages: Option<OpenPages>,
}

/// The settings in the file at `path`. A file that doesn't exist holds none. A file that can't
/// be read, or a value Halter doesn't know, gives none for what it spoils and says why, so a
/// bad file never stops Halter opening.
pub(crate) fn read(path: &Path) -> (Settings, Option<String>) {
    let table = match read_table(path) {
        Ok(table) => table,
        Err(problem) => return (Settings::default(), Some(problem)),
    };
    let mut problems = Vec::new();
    let mut known = |key: &str, names: &[&str]| -> Option<usize> {
        let value = table.get(key)?;
        let index = value
            .as_str()
            .and_then(|name| names.iter().position(|known| *known == name));
        if index.is_none() {
            problems.push(format!(
                "{key} = {value} is not one of {}",
                names.join(", ")
            ));
        }
        index
    };
    let older_view = older_view(&table);
    let view = older_view.or_else(|| known("view", &VIEW_NAMES).map(|index| VIEWS[index]));
    let spacing = known("spacing", &SPACING_NAMES).map(|index| SPACINGS[index]);
    let theme = known("theme", &THEME_NAMES).map(|index| THEMES[index]);
    let bell = known("bell", &BELL_NAMES).map(|index| BELLS[index]);
    let step_titles = known("step_titles", &STEP_TITLES_NAMES).map(|index| STEP_TITLES[index]);
    let open_pages = known("open_pages", &OPEN_PAGES_NAMES).map(|index| OPEN_PAGES[index]);
    let problem = (!problems.is_empty())
        .then(|| format!("{} is not used: {}", path.display(), problems.join("; ")));
    (
        Settings {
            view,
            spacing,
            theme,
            bell,
            step_titles,
            open_pages,
        },
        problem,
    )
}

/// Keeps `setting` in the file at `path`, with the file's other keys and values, and creates
/// the file and its folder when they don't exist. Comments in the file are not kept, since
/// Halter writes the file and nobody needs to edit it by hand.
///
/// The file is replaced whole, so a crash part way leaves the old one. Two sessions that save
/// at the same moment each write a whole file, and the later one wins.
pub(crate) fn remember(path: &Path, setting: Setting) -> Result<(), String> {
    let mut table = read_table(path)?;
    let (key, name) = match setting {
        Setting::View(view) => ("view", view.name()),
        Setting::Spacing(spacing) => ("spacing", spacing_name(spacing)),
        Setting::Theme(theme) => ("theme", theme.name()),
        Setting::Bell(bell) => ("bell", bell_name(bell)),
        Setting::StepTitles(titles) => ("step_titles", step_titles_name(titles)),
        Setting::OpenPages(open) => ("open_pages", open_pages_name(open)),
    };
    table.insert(key.to_owned(), Value::String(name.to_owned()));
    write_whole(path, &table.to_string())
        .map_err(|error| format!("cannot save {}: {error}", path.display()))
}

const VIEWS: [View; 3] = [View::Summary, View::Steps, View::Full];
const VIEW_NAMES: [&str; 3] = ["summary", "steps", "full"];
/// Names that a file can still hold for a view, each with the view that stands in its place now.
const OLDER_VIEW_NAMES: [(&str, View); 2] = [("folded", View::Summary), ("outline", View::Steps)];
const SPACINGS: [Spacing; 2] = [Spacing::Roomy, Spacing::Compact];
const SPACING_NAMES: [&str; 2] = ["roomy", "compact"];
const THEMES: [ThemeName; 4] = [
    ThemeName::Auto,
    ThemeName::Dark,
    ThemeName::Light,
    ThemeName::Terminal,
];
const THEME_NAMES: [&str; 4] = ["auto", "dark", "light", "terminal"];

const BELLS: [Bell; 2] = [Bell::On, Bell::Off];
const BELL_NAMES: [&str; 2] = ["on", "off"];

const STEP_TITLES: [StepTitles; 2] = [StepTitles::Descriptive, StepTitles::FileNames];
const STEP_TITLES_NAMES: [&str; 2] = ["descriptive", "file names"];
const OPEN_PAGES: [OpenPages; 2] = [OpenPages::On, OpenPages::Off];
const OPEN_PAGES_NAMES: [&str; 2] = ["on", "off"];

pub(crate) fn open_pages_name(open: OpenPages) -> &'static str {
    match open {
        OpenPages::On => OPEN_PAGES_NAMES[0],
        OpenPages::Off => OPEN_PAGES_NAMES[1],
    }
}

fn older_view(table: &Table) -> Option<View> {
    let name = table.get("view")?.as_str()?;
    let mut older = OLDER_VIEW_NAMES.iter();
    older
        .find(|(older, _)| *older == name)
        .map(|(_, view)| *view)
}

pub(crate) fn bell_name(bell: Bell) -> &'static str {
    match bell {
        Bell::On => BELL_NAMES[0],
        Bell::Off => BELL_NAMES[1],
    }
}

pub(crate) fn step_titles_name(titles: StepTitles) -> &'static str {
    match titles {
        StepTitles::Descriptive => STEP_TITLES_NAMES[0],
        StepTitles::FileNames => STEP_TITLES_NAMES[1],
    }
}

pub(crate) fn spacing_name(spacing: Spacing) -> &'static str {
    match spacing {
        Spacing::Roomy => SPACING_NAMES[0],
        Spacing::Compact => SPACING_NAMES[1],
    }
}

/// The file's table, or an empty one when there is no file.
fn read_table(path: &Path) -> Result<Table, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Table::new()),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    text.parse::<Table>()
        .map_err(|error| format!("{} is not TOML: {}", path.display(), error.message()))
}

/// Writes `text` to a file beside `path`, named for this process so another session's save
/// can't write into it, and renames it over `path`.
fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}.new", std::process::id()));
    let mut file = fs::File::create(&beside)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&beside, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for one test, removed when the test ends.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn folder(name: &str) -> Folder {
        let path =
            std::env::temp_dir().join(format!("halter-settings-{}-{name}", std::process::id()));
        fs::remove_dir_all(&path).ok();
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    #[test]
    fn no_file_holds_no_settings_and_says_nothing() {
        let folder = folder("none");

        assert_eq!(
            read(&folder.path().join("ui.toml")),
            (Settings::default(), None)
        );
    }

    #[test]
    fn what_was_remembered_comes_back() {
        let folder = folder("back");
        let path = folder.path().join("home").join("ui.toml");

        remember(&path, Setting::View(View::Steps)).unwrap();
        remember(&path, Setting::Spacing(Spacing::Compact)).unwrap();
        remember(&path, Setting::View(View::Full)).unwrap();
        remember(&path, Setting::Theme(ThemeName::Light)).unwrap();
        remember(&path, Setting::Bell(Bell::Off)).unwrap();
        remember(&path, Setting::StepTitles(StepTitles::FileNames)).unwrap();
        remember(&path, Setting::OpenPages(OpenPages::Off)).unwrap();

        assert_eq!(
            read(&path),
            (
                Settings {
                    view: Some(View::Full),
                    spacing: Some(Spacing::Compact),
                    theme: Some(ThemeName::Light),
                    bell: Some(Bell::Off),
                    step_titles: Some(StepTitles::FileNames),
                    open_pages: Some(OpenPages::Off),
                },
                None
            )
        );
        let left: Vec<_> = fs::read_dir(folder.path().join("home")).unwrap().collect();
        assert_eq!(left.len(), 1, "only ui.toml is left: {left:?}");
    }

    #[test]
    fn a_view_kept_under_an_older_name_opens_the_one_in_its_place() {
        let folder = folder("older");
        let path = folder.path().join("ui.toml");
        for (name, view) in [("folded", View::Summary), ("outline", View::Steps)] {
            fs::write(&path, format!("view = \"{name}\"\n")).unwrap();
            let kept = Settings {
                view: Some(view),
                ..Settings::default()
            };
            assert_eq!(read(&path), (kept, None));
        }
    }

    #[test]
    fn remembering_keeps_what_else_the_file_holds() {
        let folder = folder("keeps");
        let path = folder.path().join("ui.toml");
        fs::write(&path, "colour = \"warm\"\nview = \"full\"\n").unwrap();

        remember(&path, Setting::Spacing(Spacing::Roomy)).unwrap();

        let table: Table = fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(table["colour"].as_str(), Some("warm"));
        assert_eq!(table["view"].as_str(), Some("full"));
        assert_eq!(table["spacing"].as_str(), Some("roomy"));
    }

    #[test]
    fn a_value_halter_does_not_know_is_left_out_and_named() {
        let folder = folder("unknown");
        let path = folder.path().join("ui.toml");
        fs::write(&path, "view = \"sideways\"\nspacing = \"compact\"\n").unwrap();

        let (settings, problem) = read(&path);

        assert_eq!(
            settings,
            Settings {
                view: None,
                spacing: Some(Spacing::Compact),
                theme: None,
                bell: None,
                step_titles: None,
                open_pages: None,
            }
        );
        let problem = problem.unwrap();
        assert!(
            problem.contains("view = \"sideways\" is not one of summary, steps, full"),
            "{problem}"
        );
    }

    #[test]
    fn a_file_that_is_not_toml_gives_no_settings_and_says_so() {
        let folder = folder("broken");
        let path = folder.path().join("ui.toml");
        fs::write(&path, "view = \n").unwrap();

        let (settings, problem) = read(&path);

        assert_eq!(settings, Settings::default());
        assert!(problem.unwrap().contains("is not TOML"));
        assert!(
            remember(&path, Setting::View(View::Full)).is_err(),
            "a broken file is not written over"
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_gives_no_settings_and_is_not_written_over() {
        let folder = folder("unreadable");
        let path = folder.path().join("ui.toml");
        fs::create_dir(&path).unwrap();

        let (settings, problem) = read(&path);

        assert_eq!(settings, Settings::default());
        assert!(problem.unwrap().contains("cannot read"));
        assert!(remember(&path, Setting::View(View::Full)).is_err());
    }
}
