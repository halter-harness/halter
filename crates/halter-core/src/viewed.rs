//! What was made of a file the model asked to see, and what the model is told of it.

use crate::file_reader::request::{PdfText, WrittenPicture};
use crate::view_input::ViewInput;

/// The longest text of a PDF that the model gets in the result itself, in bytes.
pub(crate) const LONGEST_SHOWN_TEXT: usize = 8 * 1024;

/// The most ranges of pages a result names.
const MOST_RANGES: usize = 20;

/// A file as the model is to see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewed {
    /// What was asked for.
    pub(crate) asked: ViewInput,
    /// The SHA-256 of the file, in lowercase hex.
    pub(crate) source_sha256: String,
    /// What was made of it.
    pub(crate) made: Made,
}

/// What was made of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Made {
    /// A picture, whose bytes a model reads.
    Picture {
        picture: WrittenPicture,
        bytes: Vec<u8>,
    },
    /// The text of a PDF.
    Text { text: PdfText, words: String },
}

/// What the model reads in place of a picture when it reads none.
pub(crate) const READS_NO_PICTURES: &str = "This model can't read pictures.";

/// What the model reads in place of a picture when nobody said whether it reads any.
pub(crate) const MAY_READ_NO_PICTURES: &str = "Nobody has said whether this model can read \
    pictures, so it was not sent. If it can, the user can set reads_pictures = true under [model] \
    in the profile.";

/// What the model reads in place of a picture when its reply asked for too many.
pub(crate) const TOO_MANY_IN_STEP: &str = "It is not shown, since one step holds at most 20 pictures \
    and 10 MB of them. Open the rest in your next step.";

/// What the model reads in place of a picture when a message brought too many.
pub(crate) const TOO_MANY_IN_MESSAGE: &str = "It was not sent, since one message holds at most 20 \
    pictures and 10 MB of them.";

/// The line after that, when its file was saved.
pub(crate) const VIEW_LINE: &str = "View {file} if you need it.";

/// The line under a picture that came with a message, whose file was saved.
pub(crate) const REGION_LINE: &str = "For a part of it at full size, view {file} with a region.";

/// The line above the text of a PDF that came with a message, whose file was saved.
pub(crate) const PAGE_LINE: &str = "To see a page of this PDF, view {file} with page.";

/// The line under a part of a picture whose file is not the one the model was shown before.
pub(crate) const FILE_CHANGED_LINE: &str = "The file has changed since you were last shown it, so \
    this region may hold something else.";

/// What comes before the size at which the model was shown a picture.
const SHOWN_AT: &str = "shown to you at";

/// What the model is told under a part of a picture.
const REGION_PIXELS: &str = " A region is always in pixels of the whole picture as you were shown it, \
    not of this part.";

/// What a screen says for `output`, a result of the tool: a person reads there what the model got.
pub(crate) fn for_a_person(output: &str) -> String {
    output
        .replace(SHOWN_AT, "sent at")
        .replace(REGION_PIXELS, "")
}

/// What the model is told of the picture that `asked` led to.
pub(crate) fn picture_words(asked: &ViewInput, picture: &WrittenPicture) -> String {
    let (named, size) = (asked.named(), picture.size);
    let mut words = match (asked.region, asked.page) {
        (Some(_), _) => format!("{named}: {SHOWN_AT} {size}.{REGION_PIXELS}"),
        (None, Some(_)) => format!("{named}: {SHOWN_AT} {size}."),
        (None, None) => format!("{named}: picture, {}, {SHOWN_AT} {size}.", picture.original),
    };
    if picture.is_flawed {
        words.push_str("\nThe file has a flaw, so a part of the picture may be wrong or missing.");
    }
    words
}

/// What the model is told of a PDF whose `text` was read. `place` is a sentence on where the text
/// is.
pub(crate) fn pdf_words(asked: &ViewInput, text: &PdfText, place: &str) -> String {
    let mut lines = vec![
        format!("{}: PDF, {}.", asked.path, counted(text.pages, "page")),
        place.to_owned(),
    ];
    if let Some(page) = text.cut_at_page {
        lines.push(format!(
            "The text ends in page {page}, since the rest was too long or took too long. Open later \
             pages with page."
        ));
    }
    if let Some((pages, them)) = pages_that_have(text.pages_to_open.iter().copied()) {
        lines.push(format!(
            "{pages} no text that can be read. Open {them} with page."
        ));
    }
    if let Some((pages, _)) = pages_that_have(text.unseen.iter().map(|page| page.page)) {
        let words = text.unseen.iter().map(|page| page.words);
        let words = words.fold(0, u32::saturating_add);
        lines.push(format!(
            "{pages} {} that can't be seen on the page. Such words are marked [not visible: ...] \
             in the text.",
            counted(words, "word")
        ));
    }
    if let Some((pages, _)) = pages_that_have(text.no_shape.iter().copied()) {
        lines.push(format!(
            "{pages} words in a font that the file leaves out, so nobody knows whether they can be \
             seen."
        ));
    }
    match text.unchecked_from {
        Some(1) => lines.push("No page was checked for words that can't be seen.".to_owned()),
        Some(page) => lines.push(format!(
            "From page {page} on, no page was checked for words that can't be seen."
        )),
        None => {}
    }
    lines.join("\n")
}

fn counted(number: u32, thing: &str) -> String {
    match number {
        1 => format!("1 {thing}"),
        _ => format!("{number} {thing}s"),
    }
}

/// The start of a sentence about `pages`, which are in order, such as `Pages 3 and 88 to 91 have`,
/// and the word that stands for them later in it. None when there are none.
fn pages_that_have(pages: impl Iterator<Item = u32>) -> Option<(String, &'static str)> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for page in pages {
        match ranges.last_mut() {
            Some((_, last)) if last.checked_add(1) == Some(page) => *last = page,
            _ => ranges.push((page, page)),
        }
    }
    if let [(only, last)] = ranges.as_slice()
        && only == last
    {
        return Some((format!("Page {only} has"), "it"));
    }
    let left_out: u64 = ranges
        .iter()
        .skip(MOST_RANGES)
        .map(|(first, last)| u64::from(*last) - u64::from(*first) + 1)
        .sum();
    let shown = ranges.iter().take(MOST_RANGES);
    let mut names: Vec<String> = shown
        .map(|(first, last)| match last - first {
            0 => first.to_string(),
            _ => format!("{first} to {last}"),
        })
        .collect();
    if left_out > 0 {
        names.push(format!("{left_out} more"));
    }
    let last = names.pop()?;
    let listed = match names.as_slice() {
        [] => last,
        first => format!("{} and {last}", first.join(", ")),
    };
    Some((format!("Pages {listed} have"), "them"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts(pages: &[u32]) -> Option<(String, &'static str)> {
        pages_that_have(pages.iter().copied())
    }

    #[test]
    fn neighbouring_pages_are_named_as_a_range_and_a_long_list_is_cut() {
        assert_eq!(starts(&[]), None);
        assert_eq!(starts(&[7]), Some(("Page 7 has".to_owned(), "it")));
        assert_eq!(
            starts(&[88, 89, 90, 91]),
            Some(("Pages 88 to 91 have".to_owned(), "them"))
        );
        assert_eq!(
            starts(&[1, 3, 4, 9]),
            Some(("Pages 1, 3 to 4 and 9 have".to_owned(), "them"))
        );
        let every_second: Vec<u32> = (1..=23).map(|page| page * 2).chain([47]).collect();
        let (named, _) = starts(&every_second).unwrap();
        assert!(named.ends_with("38, 40 and 4 more have"), "{named}");
    }
}
