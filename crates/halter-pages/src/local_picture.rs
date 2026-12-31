//! Puts a picture from the user's machine into a page.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// The most bytes of one picture.
pub const MOST_PICTURE: usize = 5 * 1024 * 1024;

/// The address that holds the picture `file` itself, or none when it is no PNG, JPEG, GIF, WebP or
/// SVG. The name of the file doesn't matter. In an `<img>` an SVG runs no script and loads nothing.
pub(crate) fn picture_address(file: &[u8]) -> Option<String> {
    let format = picture_format(file)?;
    Some(format!(
        "data:image/{format};base64,{}",
        STANDARD.encode(file)
    ))
}

/// What a browser calls the format of the picture `file`.
fn picture_format(file: &[u8]) -> Option<&'static str> {
    if file.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if file.starts_with(b"\xff\xd8\xff") {
        Some("jpeg")
    } else if file.starts_with(b"GIF87a") || file.starts_with(b"GIF89a") {
        Some("gif")
    } else if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else if std::str::from_utf8(file).is_ok_and(is_svg) {
        Some("svg+xml")
    } else {
        None
    }
}

/// Whether `text` is XML that has an SVG picture in it.
fn is_svg(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with('<')
        && text.contains("<svg")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_known_by_its_bytes() {
        for (file, format) in [
            (&b"\x89PNG\r\n\x1a\nrest"[..], Some("png")),
            (b"\xff\xd8\xff\xe0", Some("jpeg")),
            (b"GIF87a", Some("gif")),
            (b"GIF89a", Some("gif")),
            (b"RIFF\x10\0\0\0WEBPVP8 ", Some("webp")),
            (b"RIFF\x10\0\0\0WAVEfmt ", None),
            (b"XXXX\x10\0\0\0WEBPVP8 ", None),
            (b"<svg xmlns='x'/>", Some("svg+xml")),
            (
                b"\xef\xbb\xbf\n<?xml version='1.0'?><svg/>",
                Some("svg+xml"),
            ),
            (b"<html></html>", None),
            (b"It names <svg> in a sentence.", None),
            (b"<svg>\xff</svg>", None),
            (b"", None),
        ] {
            assert_eq!(picture_format(file), format, "{file:?}");
        }
    }
}
