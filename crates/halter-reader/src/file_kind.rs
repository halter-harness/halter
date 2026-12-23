//! Tells what a file is by its first bytes, whatever its name says.

use halter_core::file_reader::request::{FileKind, PictureFormat, UnreadFormat};

/// What the bytes of `file` are.
///
/// Only the start is looked at, so a file that is cut short or broken further on still has its
/// kind. A file counts as text when all of it is UTF-8 without a zero byte, or when it starts as
/// UTF-16 does, so an SVG picture is text.
pub fn file_kind(file: &[u8]) -> FileKind {
    if let Some(format) = picture_format(file) {
        return FileKind::Picture { format };
    }
    if is_pdf(file) {
        return FileKind::Pdf;
    }
    if let Some(format) = unread_format(file) {
        return FileKind::Unread { format };
    }
    if is_text(file) {
        FileKind::Text
    } else {
        FileKind::Unknown
    }
}

fn picture_format(file: &[u8]) -> Option<PictureFormat> {
    if file.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(PictureFormat::Png)
    } else if file.starts_with(b"\xff\xd8\xff") {
        Some(PictureFormat::Jpeg)
    } else if file.starts_with(b"GIF87a") || file.starts_with(b"GIF89a") {
        Some(PictureFormat::Gif)
    } else if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
        Some(PictureFormat::WebP)
    } else {
        None
    }
}

/// Some programs write a byte order mark or an empty line before a PDF's first line.
fn is_pdf(file: &[u8]) -> bool {
    file.strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(file)
        .trim_ascii_start()
        .starts_with(b"%PDF-")
}

fn unread_format(file: &[u8]) -> Option<UnreadFormat> {
    const STARTS: [(&[u8], UnreadFormat); 12] = [
        (b"II*\0", UnreadFormat::Tiff),
        (b"MM\0*", UnreadFormat::Tiff),
        (b"PK\x03\x04", UnreadFormat::Zip),
        (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", UnreadFormat::OldOffice),
        (b"\x1f\x8b", UnreadFormat::Gzip),
        (b"\x7fELF", UnreadFormat::Program),
        (b"\xcf\xfa\xed\xfe", UnreadFormat::Program),
        (b"\xca\xfe\xba\xbe\0", UnreadFormat::Program),
        (b"SQLite format 3\0", UnreadFormat::Sqlite),
        (b"\0\0\0\x0cJXL \r\n\x87\n", UnreadFormat::JpegXl),
        (b"\xff\x0a", UnreadFormat::JpegXl),
        (b"8BPS\0\x01", UnreadFormat::Photoshop),
    ];
    let known = STARTS.iter().find(|(start, _)| file.starts_with(start));
    known
        .map(|(_, format)| *format)
        .or_else(|| boxed_picture(file))
        .or_else(|| is_bmp(file).then_some(UnreadFormat::Bmp))
}

/// HEIC and AVIF pictures come in the same kind of boxes as MP4 films. The first box names which
/// it is.
fn boxed_picture(file: &[u8]) -> Option<UnreadFormat> {
    if file.get(4..8) != Some(b"ftyp") {
        return None;
    }
    match file.get(8..12)? {
        b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => {
            Some(UnreadFormat::Heic)
        }
        b"avif" | b"avis" => Some(UnreadFormat::Avif),
        _ => None,
    }
}

/// Its two letters could start any text, so the four zero bytes that follow the size count too.
fn is_bmp(file: &[u8]) -> bool {
    file.starts_with(b"BM") && file.get(6..10) == Some(&[0; 4])
}

fn is_text(file: &[u8]) -> bool {
    let is_utf_16 = file.starts_with(b"\xff\xfe") || file.starts_with(b"\xfe\xff");
    is_utf_16 || (!file.contains(&0) && str::from_utf8(file).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_what_its_first_bytes_say() {
        let picture = |format| FileKind::Picture { format };
        let unread = |format| FileKind::Unread { format };
        for (file, kind) in [
            (
                b"\x89PNG\r\n\x1a\n\0\0".as_slice(),
                picture(PictureFormat::Png),
            ),
            (b"\xff\xd8\xff\xe0\0\x10JFIF", picture(PictureFormat::Jpeg)),
            (b"GIF87a\x01\0", picture(PictureFormat::Gif)),
            (b"GIF89a\x01\0", picture(PictureFormat::Gif)),
            (b"RIFF\x24\0\0\0WEBPVP8 ", picture(PictureFormat::WebP)),
            (b"%PDF-1.7\n%\xe2\xe3", FileKind::Pdf),
            (b"\xef\xbb\xbf\r\n%PDF-1.4\n\0", FileKind::Pdf),
            (b"II*\0\x08\0", unread(UnreadFormat::Tiff)),
            (b"MM\0*\0\0", unread(UnreadFormat::Tiff)),
            (b"\0\0\0\x18ftypheic\0\0", unread(UnreadFormat::Heic)),
            (b"\0\0\0\x18ftypavif\0\0", unread(UnreadFormat::Avif)),
            (b"BM\x46\0\0\0\0\0\0\0\x36", unread(UnreadFormat::Bmp)),
            (b"PK\x03\x04\x14\0", unread(UnreadFormat::Zip)),
            (
                b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1\0",
                unread(UnreadFormat::OldOffice),
            ),
            (b"\x1f\x8b\x08\0", unread(UnreadFormat::Gzip)),
            (b"\x7fELF\x02", unread(UnreadFormat::Program)),
            (b"SQLite format 3\0", unread(UnreadFormat::Sqlite)),
            (b"\xff\x0a\xfa", unread(UnreadFormat::JpegXl)),
            (b"8BPS\0\x01\0", unread(UnreadFormat::Photoshop)),
        ] {
            assert_eq!(file_kind(file), kind, "{file:?}");
        }
    }

    #[test]
    fn a_file_with_no_known_start_is_text_only_when_all_of_it_reads_as_text() {
        for text in [
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>".as_bytes(),
            b"",
            "caf\u{e9}\n".as_bytes(),
            b"BMW and Audi",
            b"GIF is a format",
            b"How to write %PDF-1.7 by hand",
            b"\xff\xfeh\0i\0",
            b"\xfe\xff\0h\0i",
        ] {
            assert_eq!(file_kind(text), FileKind::Text, "{text:?}");
        }
        for other in [
            b"words and a \0 byte".as_slice(),
            b"caf\xe9 in an old encoding",
            b"RIFF\x24\0\0\0WAVEfmt ",
            b"\0\0\0\x18ftypmp42\0\0",
            b"\x89PNG",
        ] {
            assert_eq!(file_kind(other), FileKind::Unknown, "{other:?}");
        }
    }
}
