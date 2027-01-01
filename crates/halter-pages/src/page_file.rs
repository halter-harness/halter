//! Puts the content of a page into one HTML file that works without Halter.

use crate::escaped::escaped;

/// What the file may load and run: its own style and the pictures in it, and nothing else.
const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; \
    form-action 'none'; base-uri 'none'";

/// The look of a page, on a screen and on paper.
pub(crate) const STYLE: &str = include_str!("page_file/style.css");

/// The HTML file of a page with this `title` and `content`, which is the content of a
/// [`Document`](crate::Document).
///
/// The file holds its style and pictures. A browser that opens it runs no script and asks no other
/// computer for anything until the reader clicks a link.
pub fn page_file(title: &str, content: &str) -> String {
    let title = escaped(title);
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\">\n\
         <meta http-equiv=\"x-dns-prefetch-control\" content=\"off\">\n\
         <meta name=\"referrer\" content=\"no-referrer\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <title>{title}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n<main>\n{content}</main>\n\
         </body>\n</html>\n"
    )
}
