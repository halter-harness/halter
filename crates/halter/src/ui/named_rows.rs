//! The rows under the writing area that say what goes with the message, before it is sent.

use std::fmt::Write as _;

use halter_core::file_reader::request::{FileKind, PdfText, PixelSize, UnreadFormat};
use halter_core::picked_file::{NotPicked, Picked, PickedFile};
use halter_core::sent_as::{NoPicture, SentAs, sent_as};
use halter_core::unseen_characters::with_unseen_written_out;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, token_count, wrap};
use crate::ui::layout::Spacing;
use crate::ui::named_files::NamedFile;
use crate::ui::step_lines::{cut, cut_front};
use crate::ui::theme::Theme;

/// The columns between a file's name and what is said of it.
const GAP: usize = 3;

/// The side of the squares that a picture's tokens are counted in, in pixels.
const TOKEN_SQUARE: u32 = 28;

/// What the rows need to know of the session's model.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a> {
    /// Its id.
    pub(crate) model: &'a str,
    /// Whether it reads pictures, or none when nobody said.
    pub(crate) reads_pictures: Option<bool>,
}

/// What is said of one file.
struct Said {
    words: String,
    /// Whether the model gets less of it than the user may think.
    is_less: bool,
}

/// The rows for `files`, at most `most` of them, in a window of `width` columns. Without room for
/// all, the last one counts the rest.
pub(crate) fn named_rows(
    files: &[&NamedFile],
    reader: Reader<'_>,
    width: usize,
    most: usize,
    spacing: Spacing,
    theme: &Theme,
) -> Vec<Line<'static>> {
    if files.is_empty() || most == 0 {
        return Vec::new();
    }
    let said = said_of(files, reader);
    let longest = files.iter().map(|file| display_width(&shown(file))).max();
    let room = width.saturating_sub(TEXT_START + MARGIN);
    let name_width = longest
        .unwrap_or_default()
        .min(room.saturating_sub(GAP) / 2);
    let mut rows = Vec::new();
    if spacing == Spacing::Roomy {
        rows.push(row("Goes with this message".to_owned(), theme.faint));
    }
    let mut left = files.len();
    for (file, said) in files.iter().zip(&said) {
        let of_file = file_rows(file, said, name_width, room, theme);
        let needs_one_more = usize::from(left > 1);
        if rows.len() + of_file.len() + needs_one_more > most {
            break;
        }
        rows.extend(of_file);
        left -= 1;
    }
    if left > 0 {
        rows.truncate(most - 1);
        let words = match (left == files.len(), left) {
            (true, 1) => "1 file goes with this message".to_owned(),
            (true, _) => format!("{left} files go with this message"),
            (false, 1) => "1 more file".to_owned(),
            (false, _) => format!("{left} more files"),
        };
        rows.push(row(cut(&words, room), theme.amber));
        return rows;
    }
    let hint = what_to_do(files, reader).map_or_else(Vec::new, |hint| wrap(hint, room));
    if rows.len() + hint.len() < most {
        rows.extend(hint.into_iter().map(|words| row(words, theme.quiet)));
    }
    rows
}

/// The rows of one file: its name and what is said of it, and where a link leads.
fn file_rows(
    file: &NamedFile,
    said: &Said,
    name_width: usize,
    room: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let name = cut_front(&shown(file), name_width);
    let gap = " ".repeat(name_width - display_width(&name) + GAP);
    let words_width = room.saturating_sub(name_width + GAP).max(1);
    let colour = if said.is_less {
        theme.amber
    } else {
        theme.quiet
    };
    let mut words = wrap(&said.words, words_width).into_iter();
    let indent = " ".repeat(TEXT_START);
    let mut rows = vec![Line::from(vec![
        Span::raw(indent.clone()),
        Span::styled(name, Style::new().fg(theme.text)),
        Span::raw(gap),
        Span::styled(words.next().unwrap_or_default(), Style::new().fg(colour)),
    ])];
    let under = " ".repeat(name_width + GAP);
    let place = file.leads_to.as_ref().map_or_else(Vec::new, |place| {
        let place = with_unseen_written_out(&place.to_string_lossy());
        wrap(&format!("It is a link to {place}"), words_width)
    });
    let rest = words.map(|words| (words, colour));
    for (words, colour) in rest.chain(place.into_iter().map(|words| (words, theme.amber))) {
        rows.push(Line::from(vec![
            Span::raw(indent.clone()),
            Span::raw(under.clone()),
            Span::styled(words, Style::new().fg(colour)),
        ]));
    }
    rows
}

fn row(words: String, colour: Color) -> Line<'static> {
    Line::from(vec![
        Span::raw(" ".repeat(TEXT_START)),
        Span::styled(words, Style::new().fg(colour)),
    ])
}

fn shown(file: &NamedFile) -> String {
    with_unseen_written_out(&file.name)
}

/// What is said of each of `files`.
fn said_of(files: &[&NamedFile], reader: Reader<'_>) -> Vec<Said> {
    let picked: Vec<&PickedFile> = files
        .iter()
        .filter_map(|file| file.read.as_ref().ok())
        .collect();
    let mut sent = sent_as(&picked, reader.reads_pictures).into_iter();
    let mut said = Vec::new();
    for file in files {
        said.push(match &file.read {
            Ok(picked) => match sent.next() {
                Some(sent) => of_a_picked(picked, sent, reader.model),
                None => less("Sends only the path.".to_owned()),
            },
            Err(why) => of_another(why),
        });
    }
    said
}

fn less(words: String) -> Said {
    Said {
        words,
        is_less: true,
    }
}

fn of_a_picked(file: &PickedFile, sent: SentAs, model: &str) -> Said {
    let words = match (sent, file.what()) {
        (SentAs::Picture, Picked::Picture(picture)) => {
            let tokens = token_count(tokens_of(picture.size));
            let size = if picture.size == picture.original {
                format!("Picture, {}, ~{tokens} tokens", picture.size)
            } else {
                format!(
                    "Picture, {}, will be sent at {}, ~{tokens} tokens",
                    picture.original, picture.size
                )
            };
            if picture.is_flawed {
                return less(format!(
                    "{size}. The file has a flaw, so a part may be wrong or missing."
                ));
            }
            size
        }
        (_, Picked::Pdf(text)) => return of_a_pdf(text),
        (SentAs::Path(NoPicture::ReadsNone), _) => {
            return less(format!("Sends only the path. {model} can't read pictures."));
        }
        (SentAs::Path(NoPicture::NobodySaid), _) => {
            return less(format!(
                "Sends only the path. Halter doesn't know whether {model} reads pictures."
            ));
        }
        (SentAs::Path(NoPicture::TooMany) | SentAs::Text, _) => {
            return less(
                "Sends only the path. One message holds at most 20 pictures and 10 MB of them."
                    .to_owned(),
            );
        }
    };
    Said {
        words,
        is_less: false,
    }
}

/// What is said of a PDF: how many pages it has, and which of them the model gets no text of.
fn of_a_pdf(text: &PdfText) -> Said {
    let counted = |pages: usize| match pages {
        1 => "1 page".to_owned(),
        pages => format!("{pages} pages"),
    };
    let pages = usize::try_from(text.pages).unwrap_or(usize::MAX);
    let unread = text.pages_to_open.len();
    let mut words = format!("PDF, {}", counted(pages));
    if unread >= pages {
        words.push_str(", with no text that can be read. The model has to look at its pages.");
        return less(words);
    }
    words.push_str(", will be sent as text the model can search");
    if unread > 0 {
        let have = if unread == 1 { "has" } else { "have" };
        // Writing to a String cannot fail.
        let _ = write!(
            words,
            ". {} {have} no text that can be read",
            counted(unread)
        );
    }
    if let Some(page) = text.cut_at_page {
        let _ = write!(words, ". The text ends in page {page}");
    }
    Said {
        words,
        is_less: unread > 0 || text.cut_at_page.is_some(),
    }
}

/// About how many tokens a picture of this size takes. Providers count each in their own way.
fn tokens_of(size: PixelSize) -> u64 {
    let squares = |side: u32| u64::from(side.div_ceil(TOKEN_SQUARE));
    squares(size.width) * squares(size.height)
}

/// What is said of a file that is no picture or PDF, or that can't be read.
fn of_another(why: &NotPicked) -> Said {
    let kind = match why {
        NotPicked::Hidden(_) => {
            return less("Hidden from commands. Sends only the name you typed.".to_owned());
        }
        NotPicked::NotRead(why) => {
            let mut letters = why.chars();
            let first = letters.next().map(char::to_uppercase);
            let why: String = first.into_iter().flatten().chain(letters).collect();
            return less(format!(
                "Sends only the path. {}.",
                why.trim_end_matches('.')
            ));
        }
        NotPicked::AnotherKind(kind) => *kind,
    };
    match kind {
        FileKind::Text => Said {
            words: "Text, sends the path, and the model reads the part it needs".to_owned(),
            is_less: false,
        },
        FileKind::Unread { format } => {
            let (name, is_picture) = unread(format);
            less(if is_picture {
                format!("{name}, sends only the path. Save it as PNG or JPEG for the model to see.")
            } else {
                format!("{name}, sends only the path")
            })
        }
        FileKind::Picture { .. } | FileKind::Pdf | FileKind::Unknown => {
            less("Sends only the path. Halter doesn't know this kind of file.".to_owned())
        }
    }
}

/// The name of a format that Halter doesn't read, and whether it is a picture.
fn unread(format: UnreadFormat) -> (&'static str, bool) {
    match format {
        UnreadFormat::Heic => ("HEIC picture", true),
        UnreadFormat::Avif => ("AVIF picture", true),
        UnreadFormat::Tiff => ("TIFF picture", true),
        UnreadFormat::Bmp => ("BMP picture", true),
        UnreadFormat::JpegXl => ("JPEG XL picture", true),
        UnreadFormat::Photoshop => ("Photoshop picture", true),
        UnreadFormat::Zip => ("ZIP or Office file", false),
        UnreadFormat::OldOffice => ("Old Office file", false),
        UnreadFormat::Gzip => ("gzip file", false),
        UnreadFormat::Program => ("Program", false),
        UnreadFormat::Sqlite => ("SQLite database", false),
    }
}

/// What the user can do when one of `files` is a picture that the model may not read.
fn what_to_do(files: &[&NamedFile], reader: Reader<'_>) -> Option<&'static str> {
    let has_a_picture = files.iter().any(|file| {
        let read = file.read.as_ref();
        read.is_ok_and(|file| matches!(file.what(), Picked::Picture(_)))
    });
    match reader.reads_pictures {
        Some(false) if has_a_picture => Some(
            "Describe what the picture shows, or start a session with a model that reads pictures.",
        ),
        None if has_a_picture => {
            Some("If it does, set reads_pictures = true under [model] in the profile.")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use halter_core::file_reader::request::{PictureFormat, WrittenPicture};

    use super::*;
    use crate::ui::theme::DARK;

    const READS: Reader<'_> = Reader {
        model: "deepseek-pro",
        reads_pictures: Some(true),
    };

    fn named(name: &str, read: Result<PickedFile, NotPicked>) -> NamedFile {
        NamedFile {
            name: name.to_owned(),
            leads_to: None,
            read,
        }
    }

    fn picture(name: &str, original: (u32, u32), size: (u32, u32), is_flawed: bool) -> NamedFile {
        let pixels = |(width, height)| PixelSize { width, height };
        let picture = WrittenPicture {
            format: PictureFormat::Png,
            size: pixels(size),
            original: pixels(original),
            is_flawed,
        };
        named(
            name,
            Ok(PickedFile::picture(name, Path::new(name), picture, vec![1])),
        )
    }

    fn pdf(name: &str, pages: u32) -> NamedFile {
        pdf_without_text_on(name, pages, &[], None)
    }

    fn pdf_without_text_on(
        name: &str,
        pages: u32,
        pages_to_open: &[u32],
        cut_at_page: Option<u32>,
    ) -> NamedFile {
        let text = PdfText {
            pages,
            cut_at_page,
            pages_to_open: pages_to_open.to_vec(),
            unseen: Vec::new(),
            no_shape: Vec::new(),
            unchecked_from: None,
        };
        let file = PickedFile::pdf(name, Path::new(name), vec![1], text, "words");
        named(name, Ok(file))
    }

    fn unread(name: &str, format: UnreadFormat) -> NamedFile {
        named(
            name,
            Err(NotPicked::AnotherKind(FileKind::Unread { format })),
        )
    }

    fn rows_in(files: &[NamedFile], reader: Reader<'_>, width: usize, most: usize) -> Vec<String> {
        let files: Vec<&NamedFile> = files.iter().collect();
        named_rows(&files, reader, width, most, Spacing::Compact, &DARK)
            .iter()
            .map(|line| line.to_string().trim_end().to_owned())
            .collect()
    }

    fn rows(files: &[NamedFile], reader: Reader<'_>) -> Vec<String> {
        rows_in(files, reader, 120, 20)
    }

    #[test]
    fn each_file_says_what_is_sent_of_it() {
        let files = [
            picture("a.png", (1385, 866), (1385, 866), false),
            picture("shots/b.png", (3000, 1876), (1568, 981), false),
            pdf("one.pdf", 1),
            pdf("bill.pdf", 12),
            named("notes.txt", Err(NotPicked::AnotherKind(FileKind::Text))),
        ];

        assert_eq!(
            rows(&files, READS),
            [
                "      a.png         Picture, 1385x866, ~1.6K tokens",
                "      shots/b.png   Picture, 3000x1876, will be sent at 1568x981, ~2K tokens",
                "      one.pdf       PDF, 1 page, will be sent as text the model can search",
                "      bill.pdf      PDF, 12 pages, will be sent as text the model can search",
                "      notes.txt     Text, sends the path, and the model reads the part it needs",
            ]
        );
    }

    #[test]
    fn a_pdf_says_what_the_model_gets_no_text_of() {
        let files = [
            pdf_without_text_on("a.pdf", 2, &[1, 2], None),
            pdf_without_text_on("b.pdf", 9, &[3], None),
            pdf_without_text_on("c.pdf", 900, &[3, 4], Some(300)),
        ];

        assert_eq!(
            rows(&files, READS),
            [
                "      a.pdf   PDF, 2 pages, with no text that can be read. The model has to look at its pages.",
                "      b.pdf   PDF, 9 pages, will be sent as text the model can search. 1 page has no text that can be read",
                "      c.pdf   PDF, 900 pages, will be sent as text the model can search. 2 pages have no text that can be read. The",
                "              text ends in page 300",
            ]
        );
    }

    #[test]
    fn a_file_that_goes_as_a_path_says_why() {
        let files = [
            unread("a.heic", UnreadFormat::Heic),
            unread("b.zip", UnreadFormat::Zip),
            named(
                "key.pem",
                Err(NotPicked::Hidden(PathBuf::from("/home/dev/key.pem"))),
            ),
            named(
                "c.png",
                Err(NotPicked::NotRead("the file is damaged".to_owned())),
            ),
            named("d.bin", Err(NotPicked::AnotherKind(FileKind::Unknown))),
            picture("e.png", (10, 10), (10, 10), true),
        ];

        assert_eq!(
            rows(&files, READS),
            [
                "      a.heic    HEIC picture, sends only the path. Save it as PNG or JPEG for the model to see.",
                "      b.zip     ZIP or Office file, sends only the path",
                "      key.pem   Hidden from commands. Sends only the name you typed.",
                "      c.png     Sends only the path. The file is damaged.",
                "      d.bin     Sends only the path. Halter doesn't know this kind of file.",
                "      e.png     Picture, 10x10, ~1 tokens. The file has a flaw, so a part may be wrong or missing.",
            ]
        );
    }

    #[test]
    fn a_picture_for_a_model_that_may_not_read_it_says_what_to_do() {
        let files = [picture("a.png", (10, 10), (10, 10), false)];
        let reader = |reads_pictures| Reader {
            reads_pictures,
            ..READS
        };

        assert_eq!(
            rows(&files, reader(Some(false))),
            [
                "      a.png   Sends only the path. deepseek-pro can't read pictures.",
                "      Describe what the picture shows, or start a session with a model that reads pictures.",
            ]
        );
        assert_eq!(
            rows(&files, reader(None)),
            [
                "      a.png   Sends only the path. Halter doesn't know whether deepseek-pro reads pictures.",
                "      If it does, set reads_pictures = true under [model] in the profile.",
            ]
        );
        assert_eq!(rows(&[pdf("b.pdf", 1)], reader(None)).len(), 1);
    }

    #[test]
    fn the_twenty_first_picture_of_a_message_goes_as_a_path() {
        let files: Vec<NamedFile> = (0..21)
            .map(|number| picture(&format!("{number:02}.png"), (10, 10), (10, 10), false))
            .collect();

        let rows = rows_in(&files, READS, 120, 30);

        assert_eq!(rows[19], "      19.png   Picture, 10x10, ~1 tokens");
        assert_eq!(
            rows[20],
            "      20.png   Sends only the path. One message holds at most 20 pictures and 10 MB of them."
        );
    }

    #[test]
    fn a_link_says_where_it_leads() {
        let mut file = pdf("b.pdf", 1);
        file.leads_to = Some(PathBuf::from("/home/dev/other\u{202e}.pdf"));

        assert_eq!(
            rows(&[file], READS),
            [
                "      b.pdf   PDF, 1 page, will be sent as text the model can search",
                "              It is a link to /home/dev/other\\u{202e}.pdf",
            ]
        );
    }

    #[test]
    fn files_without_room_are_counted() {
        let files = [pdf("a.pdf", 1), pdf("b.pdf", 1), pdf("c.pdf", 1)];

        let all = rows_in(&files, READS, 120, 3);
        assert_eq!(all.len(), 3);
        assert!(all[2].contains("c.pdf"));
        let two = rows_in(&files, READS, 120, 2);
        assert!(two[0].contains("a.pdf"));
        assert_eq!(two[1], "      2 more files");
        let two = rows_in(&[pdf("a.pdf", 1), files[1].clone()], READS, 50, 3);
        assert_eq!(two[2], "      1 more file");
        let none = rows_in(&files, READS, 120, 1);
        assert_eq!(none, ["      3 files go with this message"]);
        let none = rows_in(&files[..1], READS, 50, 1);
        assert_eq!(none, ["      1 file goes with this message"]);
        assert_eq!(rows_in(&files, READS, 120, 0), [] as [&str; 0]);

        let named: Vec<&NamedFile> = files.iter().collect();
        let under_a_heading = named_rows(&named, READS, 120, 1, Spacing::Roomy, &DARK);
        let counted: Vec<String> = under_a_heading.iter().map(Line::to_string).collect();
        assert_eq!(counted, ["      3 files go with this message"]);
    }

    #[test]
    fn a_hint_needs_a_row_to_spare() {
        let files = [picture("a.png", (10, 10), (10, 10), false)];
        let cannot = Reader {
            reads_pictures: Some(false),
            ..READS
        };

        assert_eq!(rows_in(&files, cannot, 120, 2).len(), 1);
        assert_eq!(rows_in(&files, cannot, 120, 3).len(), 2);
    }

    #[test]
    fn a_long_name_leaves_half_the_window_to_what_is_said_of_it() {
        let name = format!("{}/z.txt", "a".repeat(60));
        let text = Err(NotPicked::AnotherKind(FileKind::Text));

        let rows = rows_in(&[named(&name, text)], READS, 60, 9);

        // Of the 51 columns inside the margins, 3 part the two.
        let (shown, said) = rows[0].trim_start().split_once("   ").unwrap();
        assert_eq!(display_width(shown), 24);
        assert!(shown.ends_with("a/z.txt"), "{shown}");
        assert_eq!(said, "Text, sends the path,");
    }

    #[test]
    fn a_pdf_with_a_part_that_has_no_text_is_marked_as_less() {
        let text = |pages_to_open: &[u32], cut_at_page| PdfText {
            pages: 9,
            cut_at_page,
            pages_to_open: pages_to_open.to_vec(),
            unseen: Vec::new(),
            no_shape: Vec::new(),
            unchecked_from: None,
        };
        assert!(!of_a_pdf(&text(&[], None)).is_less);
        assert!(of_a_pdf(&text(&[3], None)).is_less);
        assert!(of_a_pdf(&text(&[], Some(4))).is_less);
    }

    #[test]
    fn nothing_is_said_of_pictures_where_a_message_has_none() {
        let file = [named("a.txt", Err(NotPicked::AnotherKind(FileKind::Text)))];
        for reads_pictures in [Some(false), None] {
            let reader = Reader {
                reads_pictures,
                ..READS
            };
            assert_eq!(rows(&file, reader).len(), 1);
        }
    }
}
