//! What is read of a PDF: the text of its pages, the pages that are better seen, and its pages
//! drawn as pictures.

use std::time::Duration;

use halter_core::clock::{Clock, ManualClock};
use halter_core::file_reader::request::{
    FileKind, MOST_TEXT, PdfText, PixelSize, Region, Unreadable, UnseenWords, WrittenPicture,
};
use halter_reader::{PictureError, read_pdf_page, read_pdf_text, read_pdf_text_unchecked};
use image::{Rgb, RgbImage};

const RED: Rgb<u8> = Rgb([255, 0, 0]);
const BLUE: Rgb<u8> = Rgb([0, 0, 255]);
const WHITE: Rgb<u8> = Rgb([255; 3]);

/// `/F` has an odd set of names. `/N` has a drawn letter with no name that says anything. `/W` is a
/// font nobody has, with letters all equally wide. `/A` and `/V` are Asian ones that aren't in the
/// file, for lines across and down. `/B` can't be read. `/L` has a full stop that stands for a
/// sentence. `/E` is in the file and leaves every letter blank.
const FONTS: &str = "<< /Font << \
    /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica \
        /Encoding << /Differences [1 /fi /ffl /Adieresis /uni202E /uE000 /uni00A0 /uni0007] >> >> \
    /N << /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] \
        /FontMatrix [0.001 0 0 0.001 0 0] /FirstChar 65 /LastChar 65 /Widths [1000] \
        /Encoding << /Differences [65 /shape7] >> \
        /CharProcs << /shape7 4 0 R >> /Resources << >> >> \
    /W << /Type /Font /Subtype /TrueType /BaseFont /Unheard /FirstChar 105 /LastChar 119 \
        /Widths [600 600 600 600 600 600 600 600 600 600 600 600 600 600 600] >> \
    /A << /Type /Font /Subtype /Type0 /BaseFont /Unheard /Encoding /UniJIS-UTF16-H \
        /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /Unheard \
        /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 6 >> >>] >> \
    /V << /Type /Font /Subtype /Type0 /BaseFont /Unheard /Encoding /UniJIS-UTF16-V \
        /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /Unheard \
        /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 6 >> >>] >> \
    /B << /Type /Font /Subtype /Type0 /BaseFont /Unheard >> \
    /L << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 5 0 R >> \
    /E << /Type /Font /Subtype /Type0 /BaseFont /Blank /Encoding /Identity-H /ToUnicode 5 0 R \
        /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Blank /DW 600 \
        /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
        /FontDescriptor << /Type /FontDescriptor /FontName /Blank /Flags 4 /FontFile2 6 0 R >> \
        >>] >> \
    >> >>";

/// What the letters of `/L` and `/E` stand for.
const MEANINGS: &str = "/CIDInit /ProcSet findresource begin begincmap /CMapName /M def \
    1 begincodespacerange <0000> <FFFF> endcodespacerange \
    1 begincodespacerange <00> <FF> endcodespacerange \
    1 beginbfchar <2E> <007000610079002000740077006900630065> endbfchar \
    1 beginbfchar <2F> <{LONG}> endbfchar \
    1 beginbfrange <0041> <005A> <0041> endbfrange \
    endcmap end";

/// How many letters one `/` of the font `/L` stands for.
const LONG: usize = 1000;

/// A font with one letter, the blank one that stands in for all that it lacks.
const BLANK_FONT: &str = "000100000006004000020020676c796600000000000000f000000001686561642db9b1ae0000006c00000036 \
    6868656103220192000000a400000024686d747802580000000000e8000000046c6f636100000000000000ec \
    000000046d61787000020002000000c8000000200001000000010000d0c3b3435f0f3cf5000303e800000000 \
    e751b86700000000e751b8670000000000000000000000030002000000000000000100000320ff3800000258 \
    0000000000000001000000000000000000000000000000010001000000010000000000000000000200000000 \
    000000000000000000000000025800000000000000000000";

/// A PDF with a page for each of `pages`: what it holds besides its content, then its content.
/// `trailer` goes to the end of the file.
fn pdf_with(pages: &[(&str, &str)], trailer: &str) -> Vec<u8> {
    let first = 7;
    let numbers: Vec<String> = (0..pages.len())
        .map(|page| format!("{} 0 R", first + page * 2))
        .collect();
    let stream = |content: &str| {
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
    };
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            pages.len(),
            numbers.join(" ")
        ),
        FONTS.to_owned(),
        stream("1000 0 0 0 1000 1000 d1 0 0 900 900 re f"),
        stream(&MEANINGS.replace("{LONG}", &"0061".repeat(LONG))),
        format!(
            "<< /Filter /ASCIIHexDecode /Length {} >>\nstream\n{BLANK_FONT}>\nendstream",
            BLANK_FONT.len() + 1
        ),
    ];
    for (index, (page, content)) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /Resources 3 0 R /Contents {} 0 R {page} >>",
            first + index * 2 + 1
        ));
        objects.push(stream(content));
    }
    let mut file = "%PDF-1.7\n".to_owned();
    let mut places = String::new();
    for (index, object) in objects.iter().enumerate() {
        places.extend([format!("{:010} 00000 n \n", file.len())]);
        file.extend([format!("{} 0 obj\n{object}\nendobj\n", index + 1)]);
    }
    let (start, count) = (file.len(), objects.len() + 1);
    let end = format!(
        "xref\n0 {count}\n0000000000 65535 f \n{places}trailer\n<< /Size {count} /Root 1 0 R \
         {trailer} >>\nstartxref\n{start}\n%%EOF\n"
    );
    (file + &end).into_bytes()
}

const LETTER_PAGE: &str = "/MediaBox [0 0 612 792]";

/// A PDF of pages in the American size with this content.
fn pdf(pages: &[&str]) -> Vec<u8> {
    let pages: Vec<_> = pages
        .iter()
        .map(|content| (LETTER_PAGE, *content))
        .collect();
    pdf_with(&pages, "")
}

fn clock() -> ManualClock {
    ManualClock::new(jiff::Timestamp::UNIX_EPOCH)
}

fn text(file: &[u8]) -> (PdfText, String) {
    read_pdf_text(file, &clock()).expect("the PDF has text")
}

fn drawn(file: &[u8], page: u32, region: Option<Region>) -> (WrittenPicture, RgbImage) {
    let (picture, bytes) = read_pdf_page(file, page, region).expect("the page can be drawn");
    let shown = image::load_from_memory(&bytes).expect("what was drawn is a picture");
    let size = PixelSize {
        width: shown.width(),
        height: shown.height(),
    };
    assert_eq!(size, picture.size);
    (picture, shown.to_rgb8())
}

fn undrawn(file: &[u8], page: u32, region: Option<Region>) -> Unreadable {
    match read_pdf_page(file, page, region) {
        Err(PictureError::Unreadable(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_places_of_the_letters_say_where_words_and_lines_end() {
    let first = "BT /F 12 Tf 72 700 Td (Total of the ) Tj (order) Tj \
        0 -20 Td [(Pay) -100 (ment due) -4000 (30) 40 (0) 40 (.50)] TJ ET \
        BT /F 12 Tf 72 640 Td (up) Tj ET BT /F 7 Tf 85.4 645 Td (2) Tj ET \
        BT /F 12 Tf 200 640 Td [(one) -300 (two)] TJ ET \
        BT /F 12 Tf 300 640 Td (right) Tj -200 0 Td (left) Tj ET";
    let second = "BT /F 12 Tf 0 1 -1 0 300 300 Tm (Turned) Tj 1 0 Td ( and up) Tj ET";
    let (read, text) = text(&pdf(&[first, second]));
    assert_eq!(
        text,
        "=== page 1 ===\nTotal of the order\nPayment due  300.50\nup2  one two  right\nleft\n\
         === page 2 ===\nTurned\nand up\n"
    );
    assert_eq!(
        read,
        PdfText {
            pages: 2,
            cut_at_page: None,
            pages_to_open: vec![],
            unseen: vec![],
            no_shape: vec![],
            unchecked_from: None,
        }
    );
}

#[test]
fn joined_letters_are_apart_and_none_steers_a_terminal() {
    let content = "BT /F 12 Tf 72 700 Td (\\001eld\\004\\006o\\002ce\\007\\003\\005) Tj ET";
    let (_, read) = text(&pdf(&[content]));
    assert_eq!(read, "=== page 1 ===\nfield offlce \u{c4}\u{fffd}\n");
}

#[test]
fn a_page_whose_text_says_too_little_is_named() {
    let drawing = "0 0 100 100 re f";
    let nameless = |letters: &str, nameless: usize| {
        let nameless = "A".repeat(nameless);
        format!("BT /F 12 Tf 72 700 Td ({letters}) Tj /N 12 Tf ({nameless}) Tj ET")
    };
    let few = nameless("123456789", 1);
    let many = nameless("1234567890", 2);
    let image = "q 99 0 0 99 0 0 cm BI /W 1 /H 1 /CS /G /BPC 8 ID x EI Q";
    let words = format!("BT /F 12 Tf 72 700 Td (Words) Tj ET {drawing}");
    let spaces = format!("BT /F 12 Tf 72 700 Td (   ) Tj ET {drawing}");
    let (read, text) = text(&pdf(&[drawing, "", &few, &many, &words, &spaces, image]));
    assert_eq!(read.pages, 7);
    assert_eq!(read.pages_to_open, [1, 4, 6, 7]);
    assert!(text.contains("123456789\u{fffd}\n"), "{text}");
}

#[test]
fn a_page_is_drawn_upright_as_large_as_every_model_takes_it() {
    // The top left quarter of the page as it is stored is red, and the rest is white.
    let content = "1 0 0 rg 0 396 306 396 re f";
    for (turned, size, left, top) in [
        ("0", (952, 1232), true, true),
        ("90", (1232, 952), false, true),
        ("180", (952, 1232), false, false),
        ("270", (1232, 952), true, false),
    ] {
        let page = format!("{LETTER_PAGE} /Rotate {turned}");
        let (picture, shown) = drawn(&pdf_with(&[(&page, content)], ""), 1, None);
        let size = PixelSize {
            width: size.0,
            height: size.1,
        };
        assert_eq!((picture.size, picture.original), (size, size), "{turned}");
        let x = if left { 20 } else { size.width - 20 };
        let y = if top { 20 } else { size.height - 20 };
        assert_eq!(*shown.get_pixel(x, y), RED, "{turned}");
        let opposite = shown.get_pixel(size.width - x, size.height - y);
        assert_eq!(*opposite, WHITE, "{turned}");
    }
}

#[test]
fn a_region_of_the_second_page_is_drawn_anew_and_larger() {
    // Two lines side by side, a tenth of a point each: too thin to tell apart on the whole page.
    let lines = "1 0 0 rg 306 0 0.1 792 re f 0 0 1 rg 306.1 0 0.1 792 re f";
    let words = "BT /F 12 Tf 72 700 Td (Whole words) Tj ET";
    let file = pdf(&["", &format!("{lines} 0 g {words}")]);
    let (picture, shown) = drawn(&file, 2, None);
    assert!(!picture.is_flawed);
    let whole = picture.size;
    assert!(shown.pixels().all(|&pixel| pixel != RED && pixel != BLUE));

    let middle = Region {
        x: whole.width / 2 - 5,
        y: 100,
        width: 10,
        height: 5,
    };
    let (picture, shown) = drawn(&file, 2, Some(middle));
    assert_eq!(picture.original, whole);
    assert_eq!((picture.size.width, picture.size.height), (1568, 784));
    let row: Vec<_> = (0..1568).map(|x| *shown.get_pixel(x, 400)).collect();
    let red = row.iter().position(|&pixel| pixel == RED).unwrap();
    let blue = row.iter().position(|&pixel| pixel == BLUE).unwrap();
    // The page's middle is that of the region.
    assert!(red.abs_diff(784) < 3, "{red}");
    assert!((blue - red).abs_diff(27) < 3, "{blue}");

    let beyond = Region {
        x: whole.width,
        ..middle
    };
    let reason = undrawn(&file, 2, Some(beyond));
    assert_eq!(reason, Unreadable::EmptyRegion { shown: whole });
    let words = "There is nothing in that region: the picture was shown at 952x1232";
    assert_eq!(reason.to_string(), words);
}

#[test]
fn a_page_that_is_not_there_is_refused_with_the_number_there_are() {
    for page in [0, 3, u32::MAX] {
        let reason = undrawn(&pdf(&["", ""]), page, None);
        assert_eq!(reason, Unreadable::NoSuchPage { page, pages: 2 });
    }
}

#[test]
fn a_pdf_that_does_not_open_says_why() {
    let (user, owner) = ("55".repeat(32), "77".repeat(32));
    let locked = |version: &str| {
        let lock = format!(
            "/ID [<00> <00>] /Encrypt << /Filter /Standard {version} /Length 128 /P -4 \
             /U <{user}> /O <{owner}> >>"
        );
        pdf_with(&[(LETTER_PAGE, "")], &lock)
    };
    assert_eq!(
        read_pdf_text(&locked("/V 2 /R 3"), &clock()),
        Err(Unreadable::Locked)
    );
    let unknown = read_pdf_text(&locked("/V 3 /R 3"), &clock());
    assert!(
        matches!(unknown, Err(Unreadable::Unsupported { .. })),
        "{unknown:?}"
    );
    for broken in [b"%PDF-1.7\nand no more".to_vec(), pdf(&[])] {
        let read = read_pdf_text(&broken, &clock());
        assert!(matches!(read, Err(Unreadable::Damaged { .. })), "{read:?}");
    }
    let kind = FileKind::Text;
    assert_eq!(
        read_pdf_text(b"hello", &clock()),
        Err(Unreadable::NotAPdf { kind })
    );
    assert_eq!(undrawn(b"hello", 1, None), Unreadable::NotAPdf { kind });
}

#[test]
fn words_that_cannot_be_seen_are_marked_and_counted() {
    let word =
        |setup: &str, place: &str, words: &str| format!("q {setup} BT {place} ({words}) Tj ET Q ");
    let usual = "/F 12 Tf 72 700 Td";
    // Each of the tricks that hide a word, with one word that is seen before it and one after.
    let covered = word("", "/F 12 Tf 72 660 Td", "pay twice") + "1 g 60 650 200 30 re f ";
    for (hidden, is_counted) in [
        (word("", "3 Tr /F 12 Tf 72 660 Td", "pay twice"), true),
        (word("1 g", "/F 12 Tf 72 660 Td", "pay twice"), true),
        (word("0.97 g", "/F 12 Tf 72 660 Td", "pay twice"), true),
        (word("", "/F 0.3 Tf 72 660 Td", "pay twice"), true),
        (covered, true),
        // Beyond the page's edges.
        (word("", "/F 12 Tf -400 660 Td", "pay twice"), false),
        (word("", "/F 12 Tf 72 900 Td", "pay twice"), false),
        (word("", "/F 12 Tf 700 660 Td", "pay twice"), false),
        (word("", "/F 12 Tf 72 -100 Td", "pay twice"), false),
    ] {
        let end = word("0 g", "/F 12 Tf 72 600 Td", "End");
        let page = word("", usual, "Start") + &hidden + &end;
        let (read, text) = text(&pdf(&["", &page]));
        assert_eq!(
            text, "=== page 1 ===\n\n=== page 2 ===\nStart\n[not visible: pay twice]\nEnd\n",
            "{hidden}"
        );
        let counted = is_counted.then_some(UnseenWords { page: 2, words: 2 });
        assert_eq!(read.unseen, Vec::from_iter(counted), "{hidden}");
        assert_eq!(read.unchecked_from, None);
    }
}

#[test]
fn small_print_light_print_and_dashes_are_not_called_unseen() {
    let page = "BT /F 5 Tf 72 700 Td (small print) Tj ET \
        0.8 g BT /F 12 Tf 72 660 Td (light print) Tj ET \
        1 g BT /F 12 Tf 72 620 Td (-) Tj ET \
        1 0 0 rg 60 570 200 30 re f 1 g BT /F 12 Tf 72 580 Td (white on red) Tj ET \
        0 g BT /F 9 Tf 0.7 0.7 -0.7 0.7 300 300 Tm (askew) Tj ET";
    let (read, text) = text(&pdf(&[page]));
    assert_eq!(read.unseen, []);
    assert_eq!(
        text,
        "=== page 1 ===\nsmall print\nlight print\n-\nwhite on red\naskew\n"
    );
}

/// A clock on which each look takes four seconds.
struct SlowClock(ManualClock);

impl Clock for SlowClock {
    fn now(&self) -> jiff::Timestamp {
        self.0.advance(Duration::from_secs(4));
        self.0.now()
    }

    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send {
        self.0.sleep(duration)
    }

    fn awake(&self) -> Duration {
        self.0.awake()
    }
}

#[test]
fn a_page_there_is_no_time_to_check_is_named_and_its_text_is_there() {
    let page = "3 Tr BT /F 12 Tf 72 700 Td (secret) Tj ET";
    let read = read_pdf_text(&pdf(&[page; 5]), &SlowClock(clock()));
    let (read, text) = read.unwrap();
    assert_eq!(read.unchecked_from, Some(3));
    // The text itself stops a little later.
    assert_eq!(read.cut_at_page, Some(4));
    let pages: Vec<u32> = read.unseen.iter().map(|it| it.page).collect();
    assert_eq!(pages, [1, 2]);
    assert_eq!(text.matches("[not visible: secret]").count(), 2);
    assert_eq!(text.matches("secret").count(), 3);
}

#[test]
fn a_clock_that_is_set_back_gives_no_more_time() {
    /// Each look takes four seconds, and then the clock is set back by an hour.
    struct SetBack(ManualClock);
    impl Clock for SetBack {
        fn now(&self) -> jiff::Timestamp {
            self.0.advance(Duration::from_secs(4));
            let looks = self.0.now().as_second() / 4;
            self.0.now() - Duration::from_secs(if looks == 3 { 3600 } else { 0 })
        }

        fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send {
            self.0.sleep(duration)
        }

        fn awake(&self) -> Duration {
            self.0.awake()
        }
    }
    let (read, _) = read_pdf_text(&pdf(&[""; 9]), &SetBack(clock())).unwrap();
    assert!(read.cut_at_page.is_some());
}

#[test]
fn text_is_read_with_no_page_looked_at() {
    let page = "3 Tr BT /F 12 Tf 72 700 Td (secret) Tj ET";
    let (read, text) = read_pdf_text_unchecked(&pdf(&[page]), &clock()).unwrap();
    assert_eq!((read.unchecked_from, read.unseen), (Some(1), vec![]));
    assert_eq!(text, "=== page 1 ===\nsecret\n");
}

#[test]
fn each_page_of_a_long_pdf_is_read_once() {
    let pages: Vec<String> = (1..=401)
        .map(|page| format!("BT /F 12 Tf 72 700 Td (p{page}) Tj ET"))
        .collect();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    let (read, text) = read_pdf_text_unchecked(&pdf(&pages), &clock()).unwrap();
    assert_eq!((read.pages, read.cut_at_page), (401, None));
    let expected: Vec<_> = (1..=401)
        .flat_map(|page| [format!("=== page {page} ==="), format!("p{page}")])
        .collect();
    assert_eq!(text.lines().collect::<Vec<_>>(), expected);
}

/// The text of a page with this content, without its heading.
fn page_text(content: &str) -> (PdfText, String) {
    let (read, text) = text(&pdf(&[content]));
    let text = text.strip_prefix("=== page 1 ===\n");
    let text = text.expect("the page has a heading");
    (read, text.trim_end().to_owned())
}

#[test]
fn bold_letters_that_are_drawn_twice_are_read_once() {
    let (_, outlined) = page_text("BT 2 Tr /F 12 Tf 72 700 Td (Total due) Tj ET");
    assert_eq!(outlined, "Total due");
    let (_, moved) = page_text(
        "BT /F 12 Tf 72 700 Td (Total) Tj ET BT /F 12 Tf 72.4 700 Td (Total) Tj ET \
         BT /F 12 Tf 72 680 Td (no) Tj (no) Tj ET",
    );
    assert_eq!(moved, "Total\nnono");
    let (_, narrow) = page_text("BT /F 12 Tf 72 700 Td (a) Tj (l) Tj (l) Tj ET");
    assert_eq!(narrow, "all");
}

#[test]
fn a_substitute_font_leaves_no_gaps_in_a_word() {
    let (_, text) = page_text("BT /W 12 Tf 72 700 Td (illiillwww) Tj ET");
    assert_eq!(text, "illiillwww");
    let widened = "BT /F 12 Tf 200 Tz 72 700 Td (wide illi) Tj ( next) Tj ET";
    assert_eq!(page_text(widened).1, "wide illi next");
}

#[test]
fn a_hidden_word_can_neither_end_its_mark_nor_lean_on_a_seen_one() {
    let (_, text) = page_text("3 Tr BT /F 12 Tf 72 700 Td (a] b [c) Tj ET");
    assert_eq!(text, "[not visible: a) b (c]");
    let (read, text) =
        page_text("BT /F 12 Tf 72 700 Td (Hello) Tj 3 Tr (secret) Tj 0 Tr (world) Tj ET");
    assert_eq!(text, "Hello[not visible: secret]world");
    assert_eq!(read.unseen, [UnseenWords { page: 1, words: 1 }]);
    // Too few to tell from an accent.
    let (read, _) = page_text("BT /F 12 Tf 72 700 Td (Hello) Tj 3 Tr (ab) Tj 0 Tr (world) Tj ET");
    assert_eq!(read.unseen, []);
}

#[test]
fn a_word_with_no_size_is_counted_when_it_is_on_the_page() {
    let (read, text) =
        page_text("BT /F 12 Tf 72 700 Td (Seen) Tj 0.001 0 0 0 200 700 Tm (secret) Tj ET");
    assert_eq!(text, "Seen  [not visible: secret]");
    assert_eq!(read.unseen, [UnseenWords { page: 1, words: 1 }]);
}

#[test]
fn letters_of_another_colour_as_bright_as_their_ground_are_seen() {
    let (read, _) = page_text(
        "0 0.5 0 rg 60 690 200 30 re f 0.98 0 0 rg BT /F 12 Tf 72 700 Td (red on green) Tj ET",
    );
    assert_eq!(read.unseen, []);
}

#[test]
fn usual_print_on_a_very_long_page_is_seen() {
    let page = (
        "/MediaBox [0 0 612 14000]",
        "BT /F 10 Tf 72 7000 Td (illicit) Tj ET",
    );
    let (read, _) = text(&pdf_with(&[page], ""));
    assert_eq!(read.unseen, []);
}

#[test]
fn asian_letters_whose_font_is_missing_are_not_called_hidden() {
    let content = |font: &str, setup: &str| {
        format!("{setup} BT /{font} 12 Tf 72 700 Td <65E5672C8A9E65E5> Tj ET")
    };
    for font in ["A", "V"] {
        let (read, text) = page_text(&content(font, ""));
        assert_eq!(text, "日本語日", "{font}");
        assert_eq!((read.unseen, read.no_shape), (vec![], vec![1]), "{font}");
        let (picture, _) = drawn(&pdf(&[&content(font, "")]), 1, None);
        assert!(picture.is_flawed, "{font}");

        let (read, text) = page_text(&content(font, "3 Tr"));
        assert_eq!(text, "[not visible: 日本語日]", "{font}");
        assert!(read.no_shape.is_empty(), "{font}");
    }
}

#[test]
fn letters_that_run_down_the_page_are_seen_where_they_are() {
    let (read, text) = page_text("BT /V 12 Tf 72 700 Td <00770077> Tj ET");
    assert_eq!(text, "ww");
    assert_eq!(read.unseen, []);
}

#[test]
fn a_dot_that_stands_for_a_sentence_is_not_called_seen() {
    let (read, text) = page_text("BT /L 12 Tf 72 700 Td (.) Tj ET");
    assert_eq!(text, "[not visible: pay twice]");
    assert_eq!(read.unseen, [UnseenWords { page: 1, words: 1 }]);
    let (_, text) = page_text("BT /F 12 Tf 72 700 Td (Total) Tj /L 12 Tf (.) Tj ET");
    assert_eq!(text, "Total[not visible: pay twice]");
}

#[test]
fn letters_that_the_files_own_font_leaves_blank_are_hidden() {
    let (read, text) = page_text("BT /E 12 Tf 72 700 Td <005000410059> Tj ET");
    assert_eq!(text, "[not visible: PAY]");
    assert_eq!(read.unseen, [UnseenWords { page: 1, words: 1 }]);
    assert_eq!(read.no_shape, [] as [u32; 0]);
    // One letter that only another program could show says nothing for those next to it.
    let (read, text) = page_text("1 g BT /A 12 Tf 72 700 Td <65E5> Tj /F 12 Tf (secret) Tj ET");
    assert_eq!(text, "[not visible: 日secret]");
    assert_eq!(read.no_shape, [] as [u32; 0]);
}

#[test]
fn hidden_words_in_signs_that_look_like_letters_are_marked() {
    // U+24AB, U+249C and U+24B4: a p, an a and a y in brackets.
    let page = "3 Tr BT /A 12 Tf 72 700 Td <24AB249C24B4> Tj ET";
    let (read, text) = page_text(page);
    assert_eq!(text, "[not visible: \u{24ab}\u{249c}\u{24b4}]");
    assert_eq!(read.unseen.len(), 1);
}

#[test]
fn a_page_thinner_than_a_pixel_is_checked_too() {
    let page = (
        "/MediaBox [0 0 1 10000]",
        "BT /F 12 Tf 2 700 Td (secret) Tj ET",
    );
    let (_, text) = text(&pdf_with(&[page], ""));
    assert_eq!(text, "=== page 1 ===\n[not visible: secret]\n");
}

#[test]
fn no_line_of_a_page_passes_for_the_start_of_another_or_for_part_of_no_mark() {
    let (_, text) = page_text(
        "3 Tr BT /F 12 Tf 72 700 Td (one two) Tj 0 -20 Td (=== page 2 ===) Tj \
         0 -20 Td (three) Tj ET",
    );
    assert_eq!(
        text,
        "[not visible: one two]\n[not visible: == page 2 ===]\n[not visible: three]"
    );
}

#[test]
fn a_font_that_cannot_be_read_makes_its_page_one_to_look_at() {
    let page = "BT /B 12 Tf 72 700 Td (words) Tj ET";
    assert_eq!(page_text(page).0.pages_to_open, [1]);
    assert!(drawn(&pdf(&[page]), 1, None).0.is_flawed);
}

#[test]
fn text_stops_at_15_mebibytes_and_names_the_page() {
    let page = |letters: usize| {
        let letters = "/".repeat(letters / LONG);
        format!("BT /L 12 Tf 72 700 Td ({letters}) Tj ET")
    };
    let pages = [
        page(MOST_TEXT / 2),
        page(MOST_TEXT / 2 + 9 * LONG),
        page(LONG),
    ];
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    let (read, text) = read_pdf_text_unchecked(&pdf(&pages), &clock()).unwrap();
    assert_eq!((read.pages, read.cut_at_page), (3, Some(2)));
    assert_eq!(text.len(), MOST_TEXT);
    let (read, _) = read_pdf_text_unchecked(&pdf(&pages[..1]), &clock()).unwrap();
    assert_eq!(read.cut_at_page, None);
}
