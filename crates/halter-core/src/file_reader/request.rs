//! What Halter asks its reader process and what comes back, as plain data.
//!
//! The process gets the request as one line of JSON, then the file's bytes. It writes its reply as
//! JSON.

use std::fmt;

use serde::{Deserialize, Serialize};

/// What the reader is asked to do with a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum ReaderRequest {
    /// Say what the file is.
    Identify,
    /// Try what the sandbox must stop, and say what worked.
    TryToGetOut(Attempts),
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
    /// What the reader could do that its sandbox must stop.
    GotOut {
        /// Each thing that worked, and nothing when the sandbox holds.
        ways: Vec<WayOut>,
    },
}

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
