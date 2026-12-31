//! Turns a Markdown text into the content of a page.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use percent_encoding::percent_decode_str;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, html};
use url::Url;

use crate::code_html::code_html;
use crate::escaped::escaped;
use crate::link_target::{LinkTarget, names_host};
use crate::local_picture::{MOST_PICTURE, picture_address};

/// The most bytes of Markdown that become one page.
pub const MOST_MARKDOWN: usize = 2 * 1024 * 1024;

/// The most bytes of one page, with its pictures.
pub const MOST_PAGE: usize = 20 * 1024 * 1024;

/// What a Markdown text became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// The words of its first heading, when it has one.
    pub title: Option<String>,
    /// The HTML of the page's content.
    pub content: String,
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
    /// The page would be too large.
    #[error("the page would have more than 20 MB")]
    PageTooLarge,
}

/// The paths of the pictures on the user's machine that `markdown` shows, each once and in the order
/// they come. A relative one starts from the folder of the Markdown file.
pub fn named_pictures(markdown: &str) -> Vec<String> {
    let mut paths = Vec::new();
    // A picture inside the words for another one is not shown.
    let mut depth = 0_usize;
    for event in events(markdown) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                if depth == 0
                    && let PictureSource::Local(path) = PictureSource::read(&dest_url)
                    && !paths.contains(&path)
                {
                    paths.push(path);
                }
                depth += 1;
            }
            Event::End(TagEnd::Image) => depth -= 1,
            _ => {}
        }
    }
    paths
}

/// The page content that `markdown` becomes, with `pictures` holding the bytes of each path that
/// [`named_pictures`] gives.
///
/// HTML in the text shows as text, apart from `<br>`, so nothing in it runs or loads. A picture from
/// another computer becomes a link. A link leads to a web page, a mail or a place in the page, and
/// one whose words don't name the computer it leads to has that name after it. Any other link keeps
/// only its words.
///
/// Fails when a picture is missing, too large or none, and when the text or the page is too long.
pub fn document(
    markdown: &str,
    pictures: &BTreeMap<String, Vec<u8>>,
) -> Result<Document, DocumentError> {
    if markdown.len() > MOST_MARKDOWN {
        return Err(DocumentError::MarkdownTooLong);
    }
    let mut writer = Writer::new(pictures);
    for event in events(markdown) {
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
    })
}

/// What `markdown` is made of.
fn events(markdown: &str) -> Parser<'_> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH;
    Parser::new_ext(markdown, options)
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
            LinkTarget::Refused if address.is_empty() || Url::parse(address).is_ok() => {
                PictureSource::Refused
            }
            LinkTarget::Refused => {
                let path = percent_decode_str(address).decode_utf8();
                PictureSource::Local(path.map_or_else(|_| address.to_owned(), Cow::into_owned))
            }
        }
    }
}

/// A link whose words are still coming.
struct OpenLink {
    target: LinkTarget,
    words: String,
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
    pictures: &'a BTreeMap<String, Vec<u8>>,
    /// The bytes of the pictures in the page so far.
    picture_bytes: usize,
    written: Vec<Event<'a>>,
    title: Option<String>,
    /// How often each name of a heading was given out.
    heading_names: HashMap<String, usize>,
    heading: Option<OpenHeading>,
    link: Option<OpenLink>,
    picture: Option<OpenPicture>,
    /// The words after the fence of the open code block, and its text so far.
    code: Option<(String, String)>,
}

impl<'a> Writer<'a> {
    fn new(pictures: &'a BTreeMap<String, Vec<u8>>) -> Writer<'a> {
        Writer {
            pictures,
            picture_bytes: 0,
            written: Vec::new(),
            title: None,
            heading_names: HashMap::new(),
            heading: None,
            link: None,
            picture: None,
            code: None,
        }
    }

    fn take(&mut self, event: Event<'a>) -> Result<(), DocumentError> {
        if self.picture.is_some() {
            return self.take_in_picture(event);
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => match &mut self.code {
                Some((_, code)) => code.push_str(&text),
                None => self.words(&text, Event::Text(text.clone())),
            },
            Event::Code(text) => self.words(&text, Event::Code(text.clone())),
            Event::InlineHtml(tag) if is_line_break(&tag) => self.words(" ", Event::HardBreak),
            Event::Html(text) | Event::InlineHtml(text) => {
                self.words(&text, Event::Text(text.clone()));
            }
            Event::SoftBreak | Event::HardBreak => self.words(" ", event),
            other => self.written.push(other),
        }
        Ok(())
    }

    /// Writes `event`, which shows `words`.
    fn words(&mut self, words: &str, event: Event<'a>) {
        if let Some(heading) = &mut self.heading {
            heading.words.push_str(words);
        }
        if let Some(link) = &mut self.link {
            link.words.push_str(words);
        }
        self.written.push(event);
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
            other => self.written.push(Event::Start(other)),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::CodeBlock => {
                if let Some((info, code)) = self.code.take() {
                    self.html(code_html(&info, &code));
                }
            }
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

    /// Gives the heading that ended a name that links in the page lead to, as GitHub does.
    fn name_heading(&mut self) {
        let Some(heading) = self.heading.take() else {
            return;
        };
        let words = in_one_line(&heading.words);
        let name: String = words
            .to_lowercase()
            .chars()
            .filter(|character| character.is_alphanumeric() || matches!(character, ' ' | '-' | '_'))
            .map(|character| if character == ' ' { '-' } else { character })
            .collect();
        let earlier = self.heading_names.entry(name.clone()).or_insert(0);
        let name = match *earlier {
            0 => name,
            earlier => format!("{name}-{earlier}"),
        };
        *earlier += 1;
        if let Some(Event::Start(Tag::Heading { id, .. })) = self.written.get_mut(heading.start) {
            *id = Some(name.into());
        }
        if self.title.is_none() && !words.is_empty() {
            self.title = Some(words);
        }
    }

    fn open_link(&mut self, target: LinkTarget) {
        match &target {
            LinkTarget::Inside(address) => {
                self.html(format!("<a href=\"{}\">", escaped(address)));
            }
            LinkTarget::Web { address, .. } | LinkTarget::Mail(address) => self.html(format!(
                "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">",
                escaped(address)
            )),
            LinkTarget::Refused => {}
        }
        self.link = Some(OpenLink {
            target,
            words: String::new(),
        });
    }

    fn close_link(&mut self) {
        let Some(link) = self.link.take() else {
            return;
        };
        if link.target == LinkTarget::Refused {
            return;
        }
        self.html("</a>");
        if let LinkTarget::Web { host, .. } = &link.target
            && !names_host(&link.words, host)
        {
            self.html(format!(" <span class=\"host\">({})</span>", escaped(host)));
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
                self.html(format!("<img src=\"{address}\" alt=\"{words}\">"));
            }
            // A link can't stand in another one.
            PictureSource::Remote(target) if self.link.is_none() => {
                let words = if words.is_empty() {
                    "picture".to_owned()
                } else {
                    words
                };
                self.open_link(target);
                self.words(&words, Event::Text(words.clone().into()));
                self.close_link();
            }
            PictureSource::Remote(_) | PictureSource::Refused => {
                self.words(&words, Event::Text(words.clone().into()));
            }
        }
        Ok(())
    }

    /// The address that holds the picture at `path`.
    fn address_of(&mut self, path: String) -> Result<String, DocumentError> {
        let Some(file) = self.pictures.get(&path) else {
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

/// Whether `tag` is the one that starts a new line, which Markdown has no other way to write in a
/// cell of a table.
fn is_line_break(tag: &str) -> bool {
    matches!(tag, "<br>" | "<br/>" | "<br />")
}

/// `words` with a single space for every run of spaces and line breaks.
fn in_one_line(words: &str) -> String {
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}
