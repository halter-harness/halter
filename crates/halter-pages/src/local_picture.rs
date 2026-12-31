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

/// Whether the first element of `text` is an SVG picture.
fn is_svg(text: &str) -> bool {
    let mut rest = text.trim_start_matches('\u{feff}');
    loop {
        rest = rest.trim_start();
        // What XML may have before its first element, and how each ends.
        let end = if rest.starts_with("<?") {
            "?>"
        } else if rest.starts_with("<!--") {
            "-->"
        } else if rest.starts_with("<!") {
            // It can hold definitions of its own, in square brackets.
            let brackets = rest.find('[').filter(|at| rest.find('>') > Some(*at));
            if brackets.is_some() { "]>" } else { ">" }
        } else {
            return rest
                .strip_prefix("<svg")
                .is_some_and(|rest| rest.starts_with([' ', '\t', '\r', '\n', '/', '>']));
        };
        let Some((_, after)) = rest.split_once(end) else {
            return false;
        };
        rest = after;
    }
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
            (
                b"<?xml version='1.0'?>\n<!-- <html> -->\n<!DOCTYPE svg [<!ENTITY a 'b'>]>\n<svg\n/>",
                Some("svg+xml"),
            ),
            (b"<!DOCTYPE svg PUBLIC 'x'><svg id='a[0]'/>", Some("svg+xml")),
            (b"<!doctype html><html><svg/></html>", None),
            (b"<!-- <svg>", None),
            (b"<svgs/>", None),
            (b"It names <svg> in a sentence.", None),
            (b"<svg>\xff</svg>", None),
            (b"", None),
        ] {
            assert_eq!(picture_format(file), format, "{file:?}");
        }
    }
}
