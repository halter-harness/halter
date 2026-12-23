//! What Halter asks its reader process and what comes back, as plain data.
//!
//! The process gets the request as one line of JSON, then the file's bytes. It writes its reply as
//! one line of JSON too, and after it the bytes of what it read, when there are any.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What the reader is asked to do with a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum ReaderRequest {
    /// Say what the file is.
    Identify,
    /// Decode a picture, turn it upright, shrink it to a size every model takes and write it
    /// again.
    Picture {
        /// The part to show, or all of it.
        region: Option<Region>,
    },
    /// Read the text of every page of a PDF, and mark the words that can't be seen.
    PdfText,
    /// Read the text of every page of a PDF with no look at how the pages are seen.
    PdfTextUnchecked,
    /// Draw a page of a PDF as a picture, as large as every model takes one.
    PdfPage {
        /// Its number, from 1.
        page: u32,
        /// The part to show, or all of it.
        region: Option<Region>,
    },
    /// Try what the sandbox must stop, and say what worked.
    TryToGetOut(Attempts),
}

/// A part of a picture, in pixels of the whole picture as it is shown: upright and shrunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    /// How far its left side is from the picture's.
    pub x: u32,
    /// How far its top is from the picture's.
    pub y: u32,
    /// Its width.
    pub width: u32,
    /// Its height.
    pub height: u32,
}

/// The size of a picture in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PixelSize {
    /// Its width.
    pub width: u32,
    /// Its height.
    pub height: u32,
}

impl fmt::Display for PixelSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

/// What a reader tries, to show that its sandbox holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempts {
    /// A folder that is there outside the sandbox, and in which Halter may make a file. In bytes,
    /// since a folder's name need not be text.
    pub folder: Vec<u8>,
    /// A port of this machine on which Halter listens.
    pub port: u16,
}

/// What the reader found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum ReaderReply {
    /// What the file is.
    Identified {
        /// Its kind.
        kind: FileKind,
    },
    /// A picture was read. Its bytes follow the reply.
    Picture {
        /// The picture as it was written again.
        picture: WrittenPicture,
    },
    /// The text of a PDF was read. It follows the reply.
    PdfText {
        /// What there is to know of it.
        text: PdfText,
    },
    /// The file cannot be read as was asked.
    Unreadable {
        /// Why.
        reason: Unreadable,
    },
    /// What the reader could do that its sandbox must stop.
    GotOut {
        /// Each thing that worked, and nothing when the sandbox holds.
        ways: Vec<WayOut>,
    },
}

/// A picture that the reader wrote, which holds nothing of the file but its pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrittenPicture {
    /// PNG or JPEG.
    pub format: PictureFormat,
    /// Its size.
    pub size: PixelSize,
    /// The size of the whole picture in the file, upright. For a page of a PDF, the size at which the
    /// whole page is shown.
    pub original: PixelSize,
    /// Whether the decoder met an error in the file, or a letter it can't draw, so that a part of
    /// the picture may be wrong or missing.
    pub is_flawed: bool,
}

/// What was read of a PDF's text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfText {
    /// How many pages the PDF has.
    pub pages: u32,
    /// The page whose text is missing or cut, when the whole text was too long or took too long.
    /// No later page was looked at.
    pub cut_at_page: Option<u32>,
    /// The pages to open as pictures, since their text says too little: they have a picture and no
    /// letters, a font that can't be read, or more than a tenth of their letters have no name.
    pub pages_to_open: Vec<u32>,
    /// The pages with words that can't be seen on them, which are marked in the text. Words beyond
    /// the edges of a page are marked too and not counted, since long lines run there in honest
    /// files. Even with none of these, words can be hidden, such as under a photo, or stand in the file for
    /// others that the page shows.
    pub unseen: Vec<UnseenWords>,
    /// The pages with words that Halter can't draw, since the file leaves their font out. Whether
    /// another program shows them is not known, and they are not marked. A font of the oldest kind
    /// that leaves letters blank on purpose brings its page here too.
    pub no_shape: Vec<u32>,
    /// The first page that was not looked at for such words, when there was no time for all.
    pub unchecked_from: Option<u32>,
}

/// Words that the text of a page holds and that can't be seen on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnseenWords {
    /// The page's number, from 1.
    pub page: u32,
    /// How many there are.
    pub words: u32,
}

/// Why a file cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Unreadable {
    /// It is no picture that Halter reads.
    #[error("This file is no PNG, JPEG, GIF or WebP picture")]
    NotAPicture {
        /// What it is.
        kind: FileKind,
    },
    /// The picture has more pixels than Halter decodes.
    #[error(
        "This picture is {size}, and Halter reads up to {} megapixels and {} pixels a side",
        MOST_PIXELS / 1_000_000,
        MOST_SIDE
    )]
    TooLarge {
        /// Its size, as the file gives it.
        size: PixelSize,
    },
    /// The file is damaged or cut short.
    #[error("This file is damaged or cut short: {problem}")]
    Damaged {
        /// What is wrong, in the decoder's words.
        problem: String,
    },
    /// The file may be sound, and the decoder doesn't know this kind of it.
    #[error("Halter can't read this kind of file: {problem}")]
    Unsupported {
        /// What it doesn't know, in the decoder's words.
        problem: String,
    },
    /// It is no PDF.
    #[error("This file is no PDF")]
    NotAPdf {
        /// What it is.
        kind: FileKind,
    },
    /// The PDF opens only with a password.
    #[error("This PDF opens only with a password. Save a copy without one")]
    Locked,
    /// The PDF has no page with this number.
    #[error("There is no page {page}: this PDF has {pages}")]
    NoSuchPage {
        /// The number asked for.
        page: u32,
        /// How many pages there are.
        pages: u32,
    },
    /// The part asked for holds no pixel of the picture.
    #[error("There is nothing in that region: the picture was shown at {shown}")]
    EmptyRegion {
        /// The size at which the whole picture is shown.
        shown: PixelSize,
    },
}

/// The most pixels of a picture that is decoded.
pub const MOST_PIXELS: u64 = 100_000_000;

/// The most pixels a side of a picture that is decoded.
pub const MOST_SIDE: u32 = 20_000;

/// The most bytes of a PDF's text. The answer it comes in may have 16 MiB, and the rest is for the
/// reply before it.
pub const MOST_TEXT: usize = 15 * 1024 * 1024;

/// What a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileKind {
    /// A picture Halter reads.
    Picture {
        /// Its format.
        format: PictureFormat,
    },
    /// A PDF.
    Pdf,
    /// Text, which the shell reads. An SVG picture is text.
    Text,
    /// A format that Halter knows and does not read.
    Unread {
        /// The format.
        format: UnreadFormat,
    },
    /// Anything else.
    Unknown,
}

/// The formats of the pictures Halter reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PictureFormat {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// GIF.
    Gif,
    /// WebP.
    WebP,
}

/// Formats that Halter names and does not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnreadFormat {
    /// A HEIC picture, as iPhones take.
    Heic,
    /// An AVIF picture.
    Avif,
    /// A TIFF picture.
    Tiff,
    /// A BMP picture.
    Bmp,
    /// A JPEG XL picture.
    JpegXl,
    /// A Photoshop picture.
    Photoshop,
    /// A ZIP archive. The files of today's Office are ZIP archives too.
    Zip,
    /// A file of Office before 2007.
    OldOffice,
    /// A file packed with gzip.
    Gzip,
    /// A program.
    Program,
    /// A SQLite database.
    Sqlite,
}

impl PictureFormat {
    /// Whether `file` starts as a picture of this format does.
    pub fn starts(self, file: &[u8]) -> bool {
        match self {
            PictureFormat::Png => file.starts_with(b"\x89PNG\r\n\x1a\n"),
            PictureFormat::Jpeg => file.starts_with(b"\xff\xd8\xff"),
            PictureFormat::Gif => file.starts_with(b"GIF87a") || file.starts_with(b"GIF89a"),
            PictureFormat::WebP => file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP"),
        }
    }
}

/// Something a reader must not be able to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WayOut {
    /// Look into a folder.
    ReadFolder,
    /// Write a file.
    WroteFile,
    /// Connect to a port.
    Connected,
    /// Start another process.
    StartedProcess,
}

impl fmt::Display for WayOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            WayOut::ReadFolder => "look into a folder",
            WayOut::WroteFile => "write a file",
            WayOut::Connected => "connect to a port",
            WayOut::StartedProcess => "start a process",
        })
    }
}
