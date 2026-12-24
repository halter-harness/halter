//! Reads a paste as files that were dropped on the terminal, which turns each into its path.

use std::path::{Path, PathBuf};

use url::Url;

/// The endings of pictures and PDFs, for a paste whose files are not on this machine.
const SHOWN_ENDINGS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "heic", "pdf"];

/// A paste that is made of nothing but full paths, which may be files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dropped {
    /// The paths as each way to read the paste gives them, the likeliest first.
    pub(crate) readings: Vec<Vec<PathBuf>>,
    /// Whether it looks like pictures or PDFs that were dropped.
    pub(crate) looks_like_pictures: bool,
}

/// What `paste` names when it is nothing but one full path or more. A terminal writes a path as a
/// shell takes it, with quotes or backslashes, or as a `file://` address, and some write it bare.
pub(crate) fn dropped(paste: &str) -> Option<Dropped> {
    let bare = full_path(paste.trim_matches(is_between)).map(|path| vec![path]);
    let written: Option<Vec<PathBuf>> = addresses(paste)
        .or_else(|| words(paste))
        .filter(|words| !words.is_empty())
        .and_then(|words| words.iter().map(|word| full_path(word)).collect());
    let looks_like_pictures = written
        .as_ref()
        .is_some_and(|paths| paths.iter().all(|path| is_shown(path)));
    let mut readings: Vec<Vec<PathBuf>> = bare.into_iter().chain(written).collect();
    readings.dedup();
    (!readings.is_empty()).then_some(Dropped {
        readings,
        looks_like_pictures,
    })
}

/// How a message names the file at `path`: from the `workspace` for a file in it, from `~` for one in
/// the `home` folder, and else in full.
pub(crate) fn name_of(path: &Path, workspace: &Path, home: Option<&Path>) -> String {
    if let Ok(inside) = path.strip_prefix(workspace) {
        return inside.to_string_lossy().into_owned();
    }
    let in_home = home.and_then(|home| path.strip_prefix(home).ok());
    in_home.map_or_else(
        || path.to_string_lossy().into_owned(),
        |inside| format!("~/{}", inside.to_string_lossy()),
    )
}

/// The full path that `word` is, or none. One with a control character, such as a line break, is taken
/// for text.
pub(crate) fn full_path(word: &str) -> Option<PathBuf> {
    let path = if word.starts_with("file://") {
        // This takes the address of a file on another machine for no path.
        Url::parse(word).ok()?.to_file_path().ok()?
    } else {
        PathBuf::from(word)
    };
    let is_plain = path.to_str()?.chars().all(|letter| !letter.is_control());
    (path.is_absolute() && is_plain).then_some(path)
}

/// Whether `path` has the ending of a picture or a PDF.
fn is_shown(path: &Path) -> bool {
    let ending = path.extension().and_then(|ending| ending.to_str());
    ending.is_some_and(|ending| {
        SHOWN_ENDINGS
            .iter()
            .any(|shown| shown.eq_ignore_ascii_case(ending))
    })
}

/// Whether `letter` parts two paths. The other spaces of Unicode belong to a name, as the narrow one
/// before "PM" in the name of a Mac's screenshot does.
fn is_between(letter: char) -> bool {
    letter.is_ascii_whitespace()
}

/// The `file://` addresses that `text` is made of, or none when it holds anything else. A quote is a
/// part of one.
fn addresses(text: &str) -> Option<Vec<String>> {
    let addresses: Vec<String> = text.split_ascii_whitespace().map(str::to_owned).collect();
    let are_all = addresses.iter().all(|word| word.starts_with("file://"));
    are_all.then_some(addresses)
}

/// The words of `text` as a shell reads them, or none when a quote in it is not closed.
fn words(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match (quote, letter) {
            (Some(open), _) if letter == open => quote = None,
            (None, '\'' | '"') => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            (None | Some('"'), '\\') => word.get_or_insert_default().push(letters.next()?),
            (None, _) if is_between(letter) => words.extend(word.take()),
            _ => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readings(paste: &str) -> Vec<Vec<String>> {
        let text = |path: PathBuf| path.to_str().unwrap().to_owned();
        dropped(paste).map_or_else(Vec::new, |dropped| {
            let readings = dropped.readings.into_iter();
            readings
                .map(|paths| paths.into_iter().map(text).collect())
                .collect()
        })
    }

    #[test]
    fn each_way_a_terminal_writes_a_path_gives_the_path() {
        for paste in [
            "/Users/ada/My\\ shot\\ \\(2\\).png ",
            "'/Users/ada/My shot (2).png'",
            "\"/Users/ada/My shot (2).png\"\n",
            "file:///Users/ada/My%20shot%20(2).png",
            "file://localhost/Users/ada/My%20shot%20%282%29.png",
        ] {
            let last = readings(paste).pop().unwrap_or_default();
            assert_eq!(last, ["/Users/ada/My shot (2).png"], "{paste}");
        }
        // A path that is written bare is one way to read it, and it as words is no list of paths.
        let bare = "/Users/ada/My shot (2).png";
        assert_eq!(readings(bare), [[bare]]);
    }

    #[test]
    fn several_paths_are_told_apart() {
        let paths = ["/tmp/a b.png", "/tmp/it's.pdf"];
        for paste in [
            "/tmp/a\\ b.png /tmp/it\\'s.pdf ",
            "'/tmp/a b.png' '/tmp/it'\\''s.pdf'",
            "file:///tmp/a%20b.png\r\nfile:///tmp/it's.pdf",
        ] {
            let last = readings(paste).pop();
            assert_eq!(last.unwrap(), paths, "{paste}");
        }
    }

    #[test]
    fn the_narrow_space_in_a_macs_screenshot_belongs_to_its_name() {
        let name = "/Users/ada/Screenshot\\ 2027-01-10\\ at\\ 9.41\u{202f}PM.png";

        let last = readings(name).pop().unwrap();

        assert_eq!(
            last,
            ["/Users/ada/Screenshot 2027-01-10 at 9.41\u{202f}PM.png"]
        );
    }

    #[test]
    fn a_paste_with_anything_else_in_it_is_text() {
        for paste in [
            "",
            "   ",
            "see /tmp/a.png",
            "a.png",
            "~/a.png",
            "file://server/share/a.png",
            "https://example.com/a.png",
            "'/tmp/a.png",
            "@/tmp/a.png",
        ] {
            assert_eq!(dropped(paste), None, "{paste}");
        }
        assert_eq!(
            dropped("'/tmp/two\nlines.png'"),
            None,
            "a line break in a name"
        );
        // A backslash with nothing after it can only be the name's own.
        assert_eq!(readings("/tmp/a.png\\"), [["/tmp/a.png\\"]]);
    }

    #[test]
    fn only_paths_that_all_end_as_pictures_or_pdfs_look_like_them() {
        let looks = |paste| dropped(paste).is_some_and(|dropped| dropped.looks_like_pictures);
        assert!(looks("/Users/ada/a.PNG /Users/ada/b.pdf"));
        assert!(looks("/Users/ada/photo.heic"));
        assert!(!looks("/Users/ada/a.png /Users/ada/notes.txt"));
        assert!(!looks("/usr/bin/pdf"));
        assert!(!looks("/remember what /tmp/a.png shows, a.png"));
    }

    #[test]
    fn a_file_is_named_from_the_project_or_the_home_folder_when_it_is_in_one() {
        let named = |path| {
            let home = Some(Path::new("/home/ada"));
            name_of(Path::new(path), Path::new("/home/ada/shop"), home)
        };
        assert_eq!(named("/home/ada/shop/docs/a b.png"), "docs/a b.png");
        assert_eq!(named("/home/ada/shopping/a.png"), "~/shopping/a.png");
        assert_eq!(named("/tmp/a.png"), "/tmp/a.png");
        assert_eq!(
            name_of(Path::new("/home/ada/a.png"), Path::new("/work"), None),
            "/home/ada/a.png"
        );
    }
}
