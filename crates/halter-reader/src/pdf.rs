//! Opens a PDF and reads the text of all its pages.

use halter_core::clock::Clock;
use halter_core::file_reader::request::{FileKind, MOST_TEXT, PdfText, Unreadable, UnseenWords};
use hayro::RenderCache;
use hayro::hayro_interpret::InterpreterCache;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData};
use jiff::{SignedDuration, Timestamp};

use crate::file_kind::file_kind;
use crate::page_ink::{PageInk, Sight};
use crate::page_letters::{PageLetters, page_letters};
use crate::page_text::{text_of, words};

/// How long pages are drawn to look for words that can't be seen, and how long text is read at
/// all. A reader is ended after 20 seconds.
const CHECK_LIMIT: SignedDuration = SignedDuration::from_secs(10);
const TEXT_LIMIT: SignedDuration = SignedDuration::from_secs(15);

/// How many pages are read before the PDF is opened anew. While it is open, what was unpacked of
/// each page stays in memory.
const PAGES_AT_ONCE: usize = 200;

/// Reads the text of every page of the PDF `file`, in the order in which the file stores it. Before
/// each page's text is a line such as `=== page 7 ===`.
///
/// What is over 15 MiB of text is left out, and what could not be read in 15 seconds by `clock`.
/// The reply names the page where the text stops. Letters whose font gives them no name stand as
/// U+FFFD.
///
/// Words that can't be seen are marked as `[not visible: ...]`. The reply counts those on the page,
/// and leaves out those beyond its edges, where long lines run in honest files. Each page is drawn
/// for that, which stops after 10 seconds, and the reply says from which page on. A single page can
/// be too much to draw and end the process.
///
/// The check misses words under a photo, and words that stand in the file for others that the page
/// shows, so no PDF is ever sure to hide nothing.
pub fn read_pdf_text(file: &[u8], clock: &impl Clock) -> Result<(PdfText, String), Unreadable> {
    text_up_to(file, MOST_TEXT, CHECK_LIMIT, clock)
}

/// Reads the text as `read_pdf_text` does, with no page drawn and no word marked.
pub fn read_pdf_text_unchecked(
    file: &[u8],
    clock: &impl Clock,
) -> Result<(PdfText, String), Unreadable> {
    text_up_to(file, MOST_TEXT, SignedDuration::ZERO, clock)
}

/// The text of every page, or its first `most` bytes, with pages drawn for `check_limit`.
fn text_up_to(
    file: &[u8],
    most: usize,
    check_limit: SignedDuration,
    clock: &impl Clock,
) -> Result<(PdfText, String), Unreadable> {
    let data = PdfData::from(file.to_vec());
    let mut stopwatch = Stopwatch::start(clock);
    let mut read = PdfText {
        pages: page_count(&open(&data)?),
        cut_at_page: None,
        pages_to_open: Vec::new(),
        unseen: Vec::new(),
        no_shape: Vec::new(),
        unchecked_from: None,
    };
    let mut text = String::new();
    let mut number = 0;
    while number < read.pages {
        let pdf = open(&data)?;
        let (cache, drawings) = (InterpreterCache::new(), RenderCache::new());
        let done = usize::try_from(number).unwrap_or(usize::MAX);
        for page in pdf.pages().iter().skip(done).take(PAGES_AT_ONCE) {
            number += 1;
            let spent = stopwatch.spent();
            if spent >= TEXT_LIMIT {
                read.cut_at_page = Some(number);
                return Ok((read, text));
            }
            if spent >= check_limit && read.unchecked_from.is_none() {
                read.unchecked_from = Some(number);
            }
            let letters = page_letters(page, &cache);
            if letters.is_better_seen() {
                read.pages_to_open.push(number);
            }
            let drawings = read.unchecked_from.is_none().then_some(&drawings);
            let page_text = checked_text(page, &letters, drawings, number, &mut read);
            // No words of the page's own can pass for the start of another page.
            let page_text = page_text.replace("=== page", "== page");
            for part in [&format!("=== page {number} ==="), &page_text] {
                text.push_str(part);
                text.push('\n');
            }
            if text.len() > most {
                text.truncate(text.floor_char_boundary(most));
                read.cut_at_page = Some(number);
                return Ok((read, text));
            }
        }
    }
    Ok((read, text))
}

/// The text of the page with this number. With `drawings` the page is drawn, its unseen words are
/// marked, and `read` is told of them.
fn checked_text<'a>(
    page: &'a Page<'a>,
    letters: &PageLetters,
    drawings: Option<&RenderCache<'a>>,
    number: u32,
    read: &mut PdfText,
) -> String {
    let words = words(letters);
    let Some(drawings) = drawings.filter(|_| !words.is_empty()) else {
        return text_of(words.into_iter().map(|word| (word, false)));
    };
    let sorted = PageInk::of(page, drawings).sort(words);
    let count = |sight| {
        let words = sorted.iter().filter(|(_, it)| *it == sight);
        words.filter(|(word, _)| !word.is_a_sign()).count()
    };
    let unseen = count(Sight::Nothing);
    if unseen > 0 {
        read.unseen.push(UnseenWords {
            page: number,
            words: u32::try_from(unseen).unwrap_or(u32::MAX),
        });
    }
    if count(Sight::NoShape) > 0 {
        read.no_shape.push(number);
    }
    let marked = sorted.into_iter().map(|(word, sight)| match sight {
        Sight::Ink | Sight::NoShape => (word, false),
        Sight::Nothing | Sight::BeyondPage => (word, true),
    });
    text_of(marked)
}

/// Adds up the time that passes. A clock that is set back takes nothing away.
struct Stopwatch<'a, C> {
    clock: &'a C,
    last: Timestamp,
    spent: SignedDuration,
}

impl<'a, C: Clock> Stopwatch<'a, C> {
    fn start(clock: &'a C) -> Stopwatch<'a, C> {
        Stopwatch {
            clock,
            last: clock.now(),
            spent: SignedDuration::ZERO,
        }
    }

    fn spent(&mut self) -> SignedDuration {
        let now = self.clock.now();
        self.spent += now.duration_since(self.last).max(SignedDuration::ZERO);
        self.last = now;
        self.spent
    }
}

/// The PDF in `data`, which has at least one page.
pub(crate) fn open(data: &PdfData) -> Result<Pdf, Unreadable> {
    let kind = file_kind(data.as_ref());
    if kind != FileKind::Pdf {
        return Err(Unreadable::NotAPdf { kind });
    }
    let damaged = |problem: &str| Unreadable::Damaged {
        problem: problem.to_owned(),
    };
    let pdf = Pdf::new(data.clone()).map_err(|error| match error {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Unreadable::Locked,
        LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => {
            Unreadable::Unsupported {
                problem: "how it is encrypted".to_owned(),
            }
        }
        LoadPdfError::Decryption(DecryptionError::InvalidEncryption) => {
            damaged("what it says of its encryption makes no sense")
        }
        LoadPdfError::Invalid => damaged("it has no list of its parts"),
    })?;
    if pdf.pages().is_empty() {
        return Err(damaged("it has no pages"));
    }
    Ok(pdf)
}

pub(crate) fn page_count(pdf: &Pdf) -> u32 {
    u32::try_from(pdf.pages().len()).unwrap_or(u32::MAX)
}
