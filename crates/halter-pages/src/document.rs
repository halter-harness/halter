//! Turns a Markdown text into the content of a page.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use percent_encoding::percent_decode_str;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, html};
use url::{ParseError, Url};

use crate::chart::chart_block;
use crate::code_html::code_html;
use crate::csv_table::{CsvError, CsvTable};
use crate::data_block::{BlockProblem, BlockSettings, DataBlock, DataSource};
use crate::escaped::{escaped, turns_text};
use crate::link_target::{LinkTarget, place_name};
use crate::local_picture::{MOST_PICTURE, picture_address};
use crate::table_html::{MOST_ROWS, table_block};

/// The most bytes of Markdown that become one page.
pub const MOST_MARKDOWN: usize = 2 * 1024 * 1024;

/// The most bytes of one CSV.
pub const MOST_CSV: usize = 10 * 1024 * 1024;

/// The most bytes that all charts and tables of a page read together.
const MOST_DATA: usize = 5 * MOST_CSV;

/// The most characters of a link with the place it leads to after it. Longer words could push that
/// name out of sight, so it comes before them.
const LONGEST_LINK: usize = 200;

/// The most bytes of one page, with its pictures.
pub const MOST_PAGE: usize = 20 * 1024 * 1024;

/// What a Markdown text became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// The words of its first heading, when it has one.
    pub title: Option<String>,
    /// The HTML of the page's content.
    pub content: String,
    /// What the page shows only in part, each as a sentence.
    pub left_out: Vec<String>,
}

/// Why a Markdown text did not become a page.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocumentError {
    /// The text is too long.
    #[error("the Markdown has more than 2 MB")]
    MarkdownTooLong,
    /// A picture that the text names was not given.
    #[error("the picture {0} is missing")]
    NoPicture(String),
    /// A picture is too large.
    #[error("the picture {0} has more than 5 MB")]
    PictureTooLarge(String),
    /// What was given for a picture is none that a page can show.
    #[error("{0} is no PNG, JPEG, GIF, WebP or SVG picture")]
    NotAPicture(String),
    /// A block of data can't be shown.
    #[error("the {block} in line {line}: {problem}")]
    Block {
        /// What it is.
        block: DataBlock,
        /// The line of the text that it starts on.
        line: usize,
        /// What is wrong with it.
        problem: BlockProblem,
    },
    /// The charts and tables read too much.
    #[error("the charts and tables read more than 50 MB together")]
    TooMuchData,
    /// The page would be too large.
    #[error("the page would have more than 20 MB")]
    PageTooLarge,
}

/// The paths of the files on the user's machine that `markdown` shows, each once and in the order
/// they come: pictures, and the CSV files of its `chart` and `table` blocks. A relative one starts
/// from the folder of the Markdown file.
pub fn named_files(markdown: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    let mut name = |path: String| {
        if seen.insert(path.clone()) {
            paths.push(path);
        }
    };
    // A picture inside the words for another one is not shown.
    let mut depth = 0_usize;
    let mut block: Option<(DataBlock, String)> = None;
    for event in Parser::new_ext(markdown, options()) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                if depth == 0
                    && let PictureSource::Local(path) = PictureSource::read(&dest_url)
                {
                    name(path);
                }
                depth += 1;
            }
            Event::End(TagEnd::Image) => depth -= 1,
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                block = DataBlock::named(&info).map(|block| (block, String::new()));
            }
            Event::Text(text) => {
                if let Some((_, settings)) = &mut block {
                    settings.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((block, text)) = block.take()
                    && let Ok(settings) = BlockSettings::read(block, &text)
                    && let DataSource::File(path) = settings.source
                {
                    name(path.to_owned());
                }
            }
            _ => {}
        }
    }
    paths
}

/// The page content that `markdown` becomes, with `files` holding the bytes of each path that
/// [`named_files`] gives.
///
/// HTML in the text shows as text, apart from `<br>`, so nothing in it runs or loads. A picture from
/// another computer becomes a link. A link leads to a web page, a mail or a place in the page, and
/// one to the web or a mail has the name of the computer or the address it leads to after it, unless its
/// words are just that. Any other link keeps only its words. A `chart` or `table` block becomes the
/// chart or table it describes.
///
/// Fails when a file is missing, too large or not what it is shown as, when a block has a mistake in
/// it, and when the text or the page is too long. Nothing is shown half right.
pub fn document(
    markdown: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<Document, DocumentError> {
    if markdown.len() > MOST_MARKDOWN {
        return Err(DocumentError::MarkdownTooLong);
    }
    let mut writer = Writer::new(files);
    let mut lines = LineCount::default();
    for (event, range) in Parser::new_ext(markdown, options()).into_offset_iter() {
        if let Event::Start(Tag::CodeBlock(_)) = event {
            writer.line = lines.up_to(markdown, range.start);
        }
        writer.take(event)?;
    }
    let mut content = String::new();
    html::push_html(&mut content, writer.written.into_iter());
    if content.len() > MOST_PAGE {
        return Err(DocumentError::PageTooLarge);
    }
    Ok(Document {
        title: writer.title,
        content,
        left_out: writer.left_out,
    })
}

/// Which parts of Markdown that not every program knows a document can use.
fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
}

/// Counts the lines of a text on the way through it.
#[derive(Debug, Default)]
struct LineCount {
    counted: usize,
    breaks: usize,
}

impl LineCount {
    /// The line that the byte at `place` of `text` stands on, from 1. No place comes before an
    /// earlier one.
    fn up_to(&mut self, text: &str, place: usize) -> usize {
        self.breaks += text[self.counted..place].matches('\n').count();
        self.counted = place;
        self.breaks + 1
    }
}

/// Where a picture of a document comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PictureSource {
    /// A file on the user's machine, at this path.
    Local(String),
    /// Another computer.
    Remote(LinkTarget),
    /// Nowhere that a page may take one from.
    Refused,
}

impl PictureSource {
    /// Where the picture at `address`, as the document has it, comes from.
    fn read(address: &str) -> PictureSource {
        match LinkTarget::read(address) {
            target @ LinkTarget::Web { .. } => PictureSource::Remote(target),
            LinkTarget::Inside(_) | LinkTarget::Mail(_) => PictureSource::Refused,
            LinkTarget::Refused => match address.strip_prefix("//") {
                Some(rest) => PictureSource::read(&format!("https://{rest}")),
                None => PictureSource::read_path(address),
            },
        }
    }

    /// As [`PictureSource::read`], for an `address` that leads to no other computer.
    fn read_path(address: &str) -> PictureSource {
        // Pages for GitHub say more about a picture after its path.
        let path = address.split(['?', '#']).next().unwrap_or_default();
        if path.is_empty() || Url::parse(address) != Err(ParseError::RelativeUrlWithoutBase) {
            return PictureSource::Refused;
        }
        let decoded = percent_decode_str(path).decode_utf8();
        PictureSource::Local(decoded.map_or_else(|_| path.to_owned(), Cow::into_owned))
    }
}

/// A link whose words are still coming.
struct OpenLink {
    target: LinkTarget,
    /// Where it starts in what is written, which is an empty piece of HTML.
    start: usize,
    words: String,
    /// Whether something in it is struck out, so that its words can read as another address.
    is_struck: bool,
    /// Whether it holds a picture, which can show an address too.
    has_picture: bool,
    /// How many links stand open in its words. A page can't have one in another, so they are words.
    inside: usize,
}

/// A picture whose words are still coming.
struct OpenPicture {
    source: PictureSource,
    words: String,
    /// How many pictures stand open in its words.
    inside: usize,
}

/// A heading whose words are still coming.
struct OpenHeading {
    /// Where it starts in what is written.
    start: usize,
    words: String,
}

/// Makes the events of a page out of those of a document.
struct Writer<'a> {
    files: &'a BTreeMap<String, Vec<u8>>,
    /// The bytes of the pictures in the page so far.
    picture_bytes: usize,
    /// The bytes that charts and tables read so far.
    data_bytes: usize,
    /// The bytes of the charts and tables in the page so far.
    data_html: usize,
    left_out: Vec<String>,
    /// The line that the open code block starts on.
    line: usize,
    written: Vec<Event<'a>>,
    title: Option<String>,
    /// The names that headings have.
    names: HashSet<String>,
    /// The last number that was put after each name.
    numbers: HashMap<String, usize>,
    heading: Option<OpenHeading>,
    link: Option<OpenLink>,
    picture: Option<OpenPicture>,
    /// The words after the fence of the open code block, and its text so far.
    code: Option<(String, String)>,
}

impl<'a> Writer<'a> {
    fn new(files: &'a BTreeMap<String, Vec<u8>>) -> Writer<'a> {
        Writer {
            files,
            picture_bytes: 0,
            data_bytes: 0,
            data_html: 0,
            left_out: Vec::new(),
            line: 1,
            written: Vec::new(),
            title: None,
            names: HashSet::new(),
            numbers: HashMap::new(),
            heading: None,
            link: None,
            picture: None,
            code: None,
        }
    }

    fn take(&mut self, event: Event<'a>) -> Result<(), DocumentError> {
        // Code stays as it is, since a block can name a file. It is cleaned when it is written.
        if let (Some((_, code)), Event::Text(text)) = (&mut self.code, &event) {
            code.push_str(text);
            return Ok(());
        }
        let event = without_turned_text(event);
        if self.picture.is_some() {
            return self.take_in_picture(event);
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(TagEnd::CodeBlock) => self.close_code()?,
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.words(&text, Event::Text(text.clone())),
            Event::Code(text) => self.words(&text, Event::Code(text.clone())),
            Event::Html(tag) | Event::InlineHtml(tag) if is_line_break(&tag) => {
                self.words(" ", Event::HardBreak);
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                self.words(&text, Event::Text(text.clone()));
            }
            Event::SoftBreak | Event::HardBreak => self.words(" ", event),
            Event::FootnoteReference(label) => {
                self.written
                    .push(Event::FootnoteReference(footnote_name(&label)));
            }
            other => self.written.push(other),
        }
        Ok(())
    }

    /// Writes `event`, which shows `words`. A link stays in one line, so that what follows it is
    /// beside it.
    fn words(&mut self, words: &str, event: Event<'a>) {
        if let Some(heading) = &mut self.heading {
            heading.words.push_str(words);
        }
        if let Some(link) = &mut self.link {
            link.words.push_str(words);
        }
        let is_break = matches!(event, Event::SoftBreak | Event::HardBreak);
        self.written.push(if is_break && self.link.is_some() {
            Event::Text(" ".into())
        } else {
            event
        });
    }

    /// Writes `html`, which is Halter's own.
    fn html(&mut self, html: impl Into<CowStr<'a>>) {
        self.written.push(Event::Html(html.into()));
    }

    fn start(&mut self, tag: Tag<'a>) {
        match tag {
            Tag::CodeBlock(kind) => {
                let info = match kind {
                    CodeBlockKind::Fenced(info) => info.into_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((info, String::new()));
            }
            Tag::HtmlBlock => self.written.push(Event::Start(Tag::Paragraph)),
            Tag::Heading { .. } => {
                self.heading = Some(OpenHeading {
                    start: self.written.len(),
                    words: String::new(),
                });
                self.written.push(Event::Start(tag));
            }
            Tag::Table(_) => {
                self.html("<div class=\"wide\">\n");
                self.written.push(Event::Start(tag));
            }
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                let target = match link_type {
                    LinkType::Email => LinkTarget::read(&format!("mailto:{dest_url}")),
                    _ => LinkTarget::read(&dest_url),
                };
                self.open_link(target);
            }
            Tag::Image { dest_url, .. } => {
                self.picture = Some(OpenPicture {
                    source: PictureSource::read(&dest_url),
                    words: String::new(),
                    inside: 0,
                });
            }
            Tag::FootnoteDefinition(label) => {
                let name = footnote_name(&label);
                self.written
                    .push(Event::Start(Tag::FootnoteDefinition(name)));
            }
            Tag::Strikethrough => {
                if let Some(link) = &mut self.link {
                    link.is_struck = true;
                }
                self.written.push(Event::Start(tag));
            }
            other => self.written.push(Event::Start(other)),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::HtmlBlock => self.written.push(Event::End(TagEnd::Paragraph)),
            TagEnd::Heading(_) => {
                self.written.push(Event::End(tag));
                self.name_heading();
            }
            TagEnd::Table => {
                self.written.push(Event::End(tag));
                self.html("</div>\n");
            }
            TagEnd::Link => self.close_link(),
            other => self.written.push(Event::End(other)),
        }
    }

    fn close_code(&mut self) -> Result<(), DocumentError> {
        let Some((info, code)) = self.code.take() else {
            return Ok(());
        };
        let Some(block) = DataBlock::named(&info) else {
            self.html(code_html(&info, &code));
            return Ok(());
        };
        let html = self.data_block(block, &code)?;
        // Counted as they come, as pictures are.
        self.data_html += html.len();
        if self.data_html > MOST_PAGE {
            return Err(DocumentError::PageTooLarge);
        }
        self.html(html);
        Ok(())
    }

    /// The HTML of a `block` with this `text`.
    fn data_block(&mut self, block: DataBlock, text: &str) -> Result<String, DocumentError> {
        let line = self.line;
        let failed = |problem| DocumentError::Block {
            block,
            line,
            problem,
        };
        let settings = BlockSettings::read(block, text).map_err(failed)?;
        let csv: &[u8] = match settings.source {
            DataSource::Inline(csv) => csv.as_bytes(),
            DataSource::File(path) => self
                .files
                .get(path)
                .ok_or_else(|| failed(BlockProblem::NoFile(path.to_owned())))?,
        };
        if csv.len() > MOST_CSV {
            return Err(failed(BlockProblem::FileTooLarge(settings.source_name())));
        }
        self.data_bytes += csv.len();
        if self.data_bytes > MOST_DATA {
            return Err(DocumentError::TooMuchData);
        }
        let data = std::str::from_utf8(csv)
            .map_err(|_| CsvError::NotText)
            .and_then(CsvTable::read)
            .map_err(|problem| {
                failed(BlockProblem::Csv {
                    source_name: settings.source_name(),
                    problem,
                })
            })?;
        let rows = data.rows.len();
        match block {
            DataBlock::Chart => {
                let chart = chart_block(&settings, &data).map_err(failed)?;
                if chart.is_thinned {
                    self.left_out.push(format!(
                        "The chart in line {line} draws the lowest and the highest of every few of \
                         its {rows} rows."
                    ));
                }
                Ok(chart.html)
            }
            DataBlock::Table => {
                if rows > MOST_ROWS {
                    self.left_out.push(format!(
                        "The table in line {line} shows the first {MOST_ROWS} of its {rows} rows."
                    ));
                }
                table_block(&settings, &data).map_err(failed)
            }
        }
    }

    /// Gives the heading that ended a name of its own, which links in the page lead to.
    fn name_heading(&mut self) {
        let Some(heading) = self.heading.take() else {
            return;
        };
        let words = in_one_line(&heading.words);
        if words.is_empty() {
            return;
        }
        let wanted = place_name(&words);
        let mut name = wanted.clone();
        while !self.names.insert(name.clone()) {
            let number = self.numbers.entry(wanted.clone()).or_insert(0);
            *number += 1;
            name = format!("{wanted}-{number}");
        }
        if let Some(Event::Start(Tag::Heading { id, .. })) = self.written.get_mut(heading.start) {
            *id = Some(name.into());
        }
        if self.title.is_none() {
            self.title = Some(words);
        }
    }

    fn open_link(&mut self, target: LinkTarget) {
        if let Some(around) = &mut self.link {
            around.inside += 1;
            return;
        }
        let start = self.written.len();
        self.html("");
        let address = match &target {
            LinkTarget::Inside(name) => Some(format!("#{name}")),
            LinkTarget::Web { address, .. } => Some(address.clone()),
            LinkTarget::Mail(address) => Some(format!("mailto:{address}")),
            LinkTarget::Refused => None,
        };
        if let Some(address) = address {
            let address = escaped(&address);
            // A link out opens beside the page, which stays as the reader left it.
            let beside = match target {
                LinkTarget::Web { .. } => " target=\"_blank\" rel=\"noopener noreferrer\"",
                LinkTarget::Inside(_) | LinkTarget::Mail(_) | LinkTarget::Refused => "",
            };
            self.html(format!("<a href=\"{address}\"{beside}>"));
        }
        self.link = Some(OpenLink {
            target,
            start,
            words: String::new(),
            is_struck: false,
            has_picture: false,
            inside: 0,
        });
    }

    fn close_link(&mut self) {
        if let Some(around) = &mut self.link
            && around.inside > 0
        {
            around.inside -= 1;
            return;
        }
        let Some(link) = self.link.take() else {
            return;
        };
        if link.target == LinkTarget::Refused {
            return;
        }
        self.html("</a>");
        // Words that hold a line through some of them are never just the address.
        let words = if link.is_struck { "" } else { &link.words };
        let Some(place) = link.target.untold_by(words) else {
            return;
        };
        let note = format!("<span class=\"host\">({})</span>", escaped(place));
        if link.has_picture || link.words.chars().count() > LONGEST_LINK {
            self.written[link.start] = Event::Html(format!("{note} ").into());
        } else {
            self.html(format!(" {note}"));
        }
    }

    /// Takes what stands between the brackets of the open picture, and shows the picture once it is
    /// closed.
    fn take_in_picture(&mut self, event: Event<'a>) -> Result<(), DocumentError> {
        let Some(picture) = &mut self.picture else {
            return Ok(());
        };
        match event {
            Event::Start(Tag::Image { .. }) => picture.inside += 1,
            Event::End(TagEnd::Image) if picture.inside > 0 => picture.inside -= 1,
            Event::End(TagEnd::Image) => {
                if let Some(picture) = self.picture.take() {
                    self.show(picture)?;
                }
            }
            Event::Text(text) | Event::Code(text) | Event::InlineHtml(text) => {
                picture.words.push_str(&text);
            }
            Event::SoftBreak | Event::HardBreak => picture.words.push(' '),
            _ => {}
        }
        Ok(())
    }

    fn show(&mut self, picture: OpenPicture) -> Result<(), DocumentError> {
        let words = picture.words;
        match picture.source {
            PictureSource::Local(path) => {
                let address = self.address_of(path)?;
                let words = escaped(&words);
                if let Some(link) = &mut self.link {
                    link.has_picture = true;
                }
                self.html(format!("<img src=\"{address}\" alt=\"{words}\">"));
            }
            PictureSource::Remote(target) => {
                self.open_link(target);
                self.words_for_picture(words);
                self.close_link();
            }
            PictureSource::Refused => self.words_for_picture(words),
        }
        Ok(())
    }

    /// Writes the `words` of a picture that is not shown.
    fn words_for_picture(&mut self, words: String) {
        let words = if words.trim().is_empty() {
            "picture".to_owned()
        } else {
            words
        };
        self.words(&words, Event::Text(words.clone().into()));
    }

    /// The address that holds the picture at `path`.
    fn address_of(&mut self, path: String) -> Result<String, DocumentError> {
        let Some(file) = self.files.get(&path) else {
            return Err(DocumentError::NoPicture(path));
        };
        if file.len() > MOST_PICTURE {
            return Err(DocumentError::PictureTooLarge(path));
        }
        // Counted as they come, since a short text can show one picture many thousand times.
        self.picture_bytes += file.len();
        if self.picture_bytes > MOST_PAGE {
            return Err(DocumentError::PageTooLarge);
        }
        picture_address(file).ok_or(DocumentError::NotAPicture(path))
    }
}

/// `event` without the characters that turn text around. The parser makes some of them from names
/// such as `&#8238;`, so they are taken out after it.
fn without_turned_text(event: Event<'_>) -> Event<'_> {
    let cleaned = |text: CowStr<'_>| -> CowStr<'_> { text.replace(turns_text, "").into() };
    match event {
        Event::Text(text) if text.contains(turns_text) => Event::Text(cleaned(text)),
        Event::Code(text) if text.contains(turns_text) => Event::Code(cleaned(text)),
        Event::Html(text) if text.contains(turns_text) => Event::Html(cleaned(text)),
        Event::InlineHtml(text) if text.contains(turns_text) => Event::InlineHtml(cleaned(text)),
        other => other,
    }
}

/// Whether `tag` is the one that starts a new line, which Markdown has no other way to write in a
/// cell of a table.
fn is_line_break(tag: &str) -> bool {
    matches!(tag.trim(), "<br>" | "<br/>" | "<br />")
}

/// The name of the footnote with this `label` in the page. No heading can have it, since a colon is
/// left out of theirs.
fn footnote_name(label: &str) -> CowStr<'static> {
    format!("note:{label}").into()
}

/// `words` with a single space for every run of spaces and line breaks.
fn in_one_line(words: &str) -> String {
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}
